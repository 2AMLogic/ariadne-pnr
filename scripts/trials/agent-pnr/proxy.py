#!/usr/bin/env python3
"""The reverse proxy between the trial's agent and one hosted model.

    proxy.py --upstream https://api.z.ai --prefix /api/coding/paas/v4 --key-file FILE --meter DIR [--cap CREDITS]

The agent's container has no route but this proxy ([the protocol](../../../docs/trials/agent-pnr-protocol.md),
Reaching a hosted model). The proxy runs in a container of its own, on the
agent's network and on one with a route out. It forwards to one host, and only
the endpoints in `ENDPOINTS` under one path prefix, matched exactly; it answers
403 to everything else, so no package index, no other host and no other part of
the host's API is reachable through it. It adds the credential from the key file.
With a cap, it forwards only priced completions after reserving their maximum cost.

It also meters. Each response's `usage`, as the model's API reports it, is
appended to `meter.jsonl` under the meter directory with the time, the path,
the model, the status and how the response ended. The capped proxy and
supervisor share the host-side reservations and stop reason in `budget.sqlite3`.
[`tokens.py`](tokens.py) turns the rows into token classes and credits.

Standard library only.
"""

import argparse
import gzip
import hashlib
import http.client
import json
import sqlite3
import ssl
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

from budget import Budget
import tokens

# Headers of one connection, which do not pass: the proxy answers or chunks itself.
HOP = ("connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer",
       "trailers", "transfer-encoding", "upgrade", "host", "content-length", "authorization",
       "accept-encoding", "content-encoding")
# What is forwarded, by method and path under the prefix, and whether it is a
# turn, which can report `usage`. The match is on the whole request target: no
# `..`, escape, query or other endpoint of the host gets the credential, and
# nothing billable goes past the meter.
ENDPOINTS = {("POST", "/chat/completions"): True, ("GET", "/models"): False}
MAX_BODY = 256 << 20
TIMEOUT = 600


def now():
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


class AdmissionRefused(ValueError):
    pass


# Business codes of an HTTP 429 that says the plan's quota or balance is used
# up, or the plan has expired. The request was not served and the run is over.
# Rate limits and overload (1302, 1305) are not among them.
# https://docs.z.ai/api-reference/api-code
QUOTA_CODES = {"1113", "1308", "1309", "1310", "1314", "1316", "1317", "1318", "1319", "1320", "1321"}
# Seconds between attempts to write a settlement that failed.
RETRY = 1
CAP_MODEL = "glm-5.4"
# The provider specifies 1M context and 128K output. Use the larger binary
# interpretation of each and price the entire input as uncached.
# https://docs.z.ai/guides/llm/glm-5.4
TOKEN_BOUND = {"input": 2**20, "output": 128 * 1024, "cache_read": 0, "cache_write": 0, "reasoning": 0}

# Only settings for a single text completion with local function tools are
# priced. An unknown option may select a different service or fan out a turn.
CHAT_FIELDS = set("""
    model messages stream stream_options tools tool_choice parallel_tool_calls tool_stream do_sample
    n max_tokens max_completion_tokens temperature top_p stop frequency_penalty
    presence_penalty seed response_format thinking reasoning_effort user
""".split())


def single_completion(body):
    try:
        request = json.loads(body)
        if not isinstance(request, dict) or request.keys() - CHAT_FIELDS or request.get("model") != CAP_MODEL:
            raise ValueError
        n = request.get("n", 1)
        if type(n) is not int or n != 1:
            raise ValueError
        messages = request.get("messages")
        if not isinstance(messages, list) or not messages:
            raise ValueError
        for message in messages:
            content = message.get("content")
            if content is None or isinstance(content, str):
                continue
            if not isinstance(content, list) or any(part.get("type") != "text" for part in content):
                raise ValueError
        for name in ("max_tokens", "max_completion_tokens"):
            if name in request and (type(request[name]) is not int or not 0 < request[name] <= TOKEN_BOUND["output"]):
                raise ValueError
        if any(tool.get("type") != "function" for tool in request.get("tools", [])):
            raise ValueError
        choice = request.get("tool_choice", "auto")
        if choice not in ("auto", "required", "none") and not (isinstance(choice, dict)
                                                               and choice.get("type") == "function"):
            raise ValueError
        # Forward exactly the JSON object checked above, including for input
        # with repeated keys. The upstream receives only JSON request headers.
        return json.dumps(request, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode()
    except (TypeError, ValueError, AttributeError, RecursionError):
        raise AdmissionRefused("unpriced completion request") from None


class Meter:
    """Host meter and, for a capped run, one durable reservation per admitted turn."""

    def __init__(self, directory, cap=None):
        self.path = Path(directory) / "meter.jsonl"
        self.lock = threading.Condition()
        self.unsettled = set()  # turns whose settlement failed and is being retried
        self.in_flight = 0
        self.turns = 0
        self.cut_prompt = None
        self.previous_cut = None
        self.budget = None
        budget = Budget(directory)
        if cap is not None:
            if self.path.exists():
                raise ValueError("a capped run needs a fresh meter")
            self.reservation = tokens.credit_units(TOKEN_BOUND, CAP_MODEL)
            if self.reservation is None:
                raise ValueError("no credit bound for the pinned model")
            budget.create(cap)
            self.budget = budget
        elif budget.path.exists():
            raise ValueError("a capped meter cannot be reopened without its budget")

    def enter(self, body, path=None, request=None):
        """Reserve before forwarding. Only a following serial request can refine a cut."""
        with self.lock:
            # No admission while the budget lags the meter.
            self.lock.wait_for(lambda: not self.unsettled)
            if self.budget:
                reason = self.budget.reserve(self.turns + 1, self.reservation)
                if reason:
                    raise AdmissionRefused(reason)
            self.turns += 1
            turn = self.turns
            others, self.in_flight = self.in_flight, self.in_flight + 1
            cut, self.cut_prompt = self.cut_prompt, None
            start = {"event": "start", "id": turn, "path": path, "request": request}
            if self.budget:
                start["reserved_units"] = self.reservation
            self._append(start)
        extends = None
        if not others and cut and prompt_prefix(body, cut[0]) == cut:
            extends = turn - 1
        return turn, others, extends

    def charge(self, row):
        """Only final, consistent GLM usage releases a reservation. A missing tail
        can conceal generation and reasoning even when no bytes reached the proxy."""
        if quota_refusal(row):
            self.previous_cut = None
            return 0
        usage = row.get("usage") or {}
        counts = tokens.classes(usage)
        prompt, completion = tokens.counted(usage.get("prompt_tokens")), tokens.counted(usage.get("completion_tokens"))
        unknown = (row.get("model", CAP_MODEL) != CAP_MODEL
                   or (prompt is not None and prompt > TOKEN_BOUND["input"])
                   or (completion is not None and completion > TOKEN_BOUND["output"]))
        final = (row.get("ended") == "done" and 200 <= row.get("status", 0) < 300
                 and counts is not None and prompt is not None and completion is not None
                 and 0 < prompt and counts["cache_read"] <= prompt and counts["reasoning"] <= completion
                 and usage.get("total_tokens", prompt + completion) == prompt + completion)
        if unknown:
            row["cost_unknown"] = True
        if unknown or not final:
            row["token_bound"] = TOKEN_BOUND
            self.previous_cut = (row["id"], CAP_MODEL, TOKEN_BOUND["input"])
            return self.reservation
        refund = tokens.input_reduction(self.previous_cut, row, CAP_MODEL, counts)
        self.previous_cut = None
        return tokens.credit_units({**counts, "input": counts["input"] - refund}, CAP_MODEL)

    def finish(self, body, row):
        cut = None
        if (not row["overlap"] and 200 <= row.get("status", 0) < 300
                and (not row.get("usage") or row.get("ended") in ("closed", "upstream"))):
            cut = prompt_prefix(body)
        with self.lock:
            if self.budget:
                charge = self.charge(row)
            self._append(row)
            if self.budget:
                self.settle(row["id"], charge, "token_bound" in row, row.get("cost_unknown", False))
            if row["id"] == self.turns:
                self.cut_prompt = cut
            self.in_flight -= 1

    def settle(self, turn, *charge):
        """Write the turn's charge to the budget, retrying until it is there.
        The caller holds the meter lock. Waiting releases it, so other turns are
        still recorded, while `enter` admits none."""
        while True:
            try:
                self.budget.settle(turn, *charge)
                break
            except sqlite3.Error as error:
                if turn not in self.unsettled:
                    print(f"proxy.py: turn {turn} is not settled, retrying: {error}", file=sys.stderr, flush=True)
                self.unsettled.add(turn)
                self.lock.wait(RETRY)
        self.unsettled.discard(turn)
        self.lock.notify_all()

    def _append(self, row):
        with open(self.path, "a") as stream:
            stream.write(json.dumps({"at": now(), **row}, sort_keys=True) + "\n")

    def write(self, **row):
        with self.lock:
            self._append(row)


def prompt_prefix(body, length=None):
    """Identify a whole request with its message history cut to `length`.
    Keep only the digest and message count in memory between requests."""
    try:
        request = json.loads(body)
    except ValueError:
        return None
    messages = request.get("messages") if isinstance(request, dict) else None
    if not isinstance(messages, list) or not messages:
        return None
    if length is None:
        length = len(messages)
    if len(messages) < length:
        return None
    if len(messages) > length:
        # GLM-5.4 preserves earlier reasoning by default. Dropping it, or
        # adding a system instruction that supersedes an earlier one, can
        # shorten a rendered prompt even with an unchanged message prefix.
        thinking = request.get("thinking", {})
        if (request.get("model") != "glm-5.4" or not isinstance(thinking, dict)
                or thinking.get("clear_thinking", False) is not False
                or "truncation" in request
                or any(not isinstance(m, dict) or m.get("role") not in ("user", "assistant", "tool")
                       for m in messages[length:])):
            return None
    request["messages"] = messages[:length]
    # Include the model, tools and settings. Preserve object order because a
    # tool schema can itself become text in the model's prompt.
    data = json.dumps(request, separators=(",", ":")).encode()
    return length, hashlib.sha256(data).digest()


def quota_refusal(row):
    return row.get("status") == 429 and row.get("error_code") in QUOTA_CODES


class TooLarge(Exception):
    pass


class ClientGone(Exception):
    """The agent's harness stopped reading."""


class UpstreamFailed(Exception):
    """The model's host failed, before or during the response."""

    def __init__(self, error):
        super().__init__()
        self.name = type(error).__name__  # the type alone: a message can hold addresses


def described(body):
    """What the meter keeps of a request: its model and whether it streams."""
    try:
        document = json.loads(body) if body else {}
    except ValueError:
        return {}
    if not isinstance(document, dict):
        return {}
    return {name: document[name] for name in ("model", "stream") if name in document}


class Proxy(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "trial-proxy"
    upstream = None
    prefix = ""
    key = ""
    meter = None

    def log_message(self, *args):
        pass  # the meter is the record

    def reply(self, status, reason, **extra):
        data = json.dumps({"error": {"message": reason, **extra}}).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def refuse(self, reason, status=403):
        self.meter.write(path=self.path, refused=reason)
        self.close_connection = True
        try:
            self.reply(status, f"refused by the trial's proxy: {reason}", type="proxy_refused")
        except OSError:
            pass

    def do_CONNECT(self):
        self.refuse("tunnels are not the model's API")

    def forward(self):
        turn = next((turn for (method, path), turn in ENDPOINTS.items()
                     if (self.command, self.path) == (method, self.prefix + path)), None)
        if turn is None:
            return self.refuse("not one of the model's endpoints")
        try:
            body = self.request_body()
        except TooLarge:
            return self.refuse("the request body is too large", 413)
        except (ValueError, OSError) as error:
            return self.refuse(f"the request body could not be read: {type(error).__name__}", 400)
        if turn and self.meter.budget:
            try:
                body = single_completion(body)
            except AdmissionRefused as error:
                reason = self.meter.budget.stop(str(error))
                return self.refuse(reason)
        row = {"method": self.command, "path": self.path, "turn": turn, "request": described(body),
               "request_bytes": len(body), "output_bytes": 0}
        if turn:
            try:
                row["id"], row["overlap"], extends = self.meter.enter(body, self.path, row["request"])
            except AdmissionRefused as error:
                return self.refuse(str(error))
            if extends is not None:
                row["extends_cut_turn"] = extends
            row["event"] = "end"
        started = time.monotonic()
        try:
            self.pass_through(body, row)
        except ClientGone:
            # A response that was read whole from the host keeps its ending.
            row.setdefault("ended", "client")
            self.close_connection = True
        except UpstreamFailed as error:
            row.update(ended="upstream", error=error.name)
            self.close_connection = True
            if "status" not in row:
                try:
                    self.reply(502, f"the model's host did not answer: {error.name}", type="proxy_upstream")
                except OSError:
                    pass
        finally:
            row["seconds"] = round(time.monotonic() - started, 1)
            if turn:
                self.meter.finish(body, row)
            else:
                self.meter.write(**row)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = do_HEAD = do_OPTIONS = forward

    def request_body(self):
        if "chunked" in self.headers.get("Transfer-Encoding", "").lower():
            parts, size = [], 0
            while True:
                length = int(self.rfile.readline(1024).split(b";")[0].strip() or b"0", 16)
                if not length:
                    while self.rfile.readline(1024) not in (b"\r\n", b"\n", b""):
                        pass  # trailers
                    return b"".join(parts)
                size += length
                if size > MAX_BODY:
                    raise TooLarge
                parts.append(self.rfile.read(length))
                self.rfile.read(2)
        length = int(self.headers.get("Content-Length") or 0)
        if length > MAX_BODY:
            raise TooLarge
        return self.rfile.read(length) if length else b""

    def connect(self):
        """A connection to the model's host, verified as that host."""
        return http.client.HTTPSConnection(self.upstream.hostname, self.upstream.port or 443,
                                           timeout=TIMEOUT, context=ssl.create_default_context())

    def pass_through(self, body, row):
        """One request to the model's host and its response back, as it is."""
        connection = self.connect()
        try:
            try:
                connection.request(self.command, self.path, body=body, headers=self.upstream_headers())
                response = connection.getresponse()
            except (http.client.HTTPException, OSError) as error:
                raise UpstreamFailed(error) from error
            row["status"] = response.status
            try:
                self.respond(response, row)
            except OSError as error:
                raise ClientGone from error
        finally:
            connection.close()

    def upstream_headers(self):
        if self.meter.budget:
            headers = {"Content-Type": "application/json", "Accept": self.headers.get("Accept", "*/*")}
            if "User-Agent" in self.headers:
                headers["User-Agent"] = self.headers["User-Agent"]
        else:
            headers = {name: value for name, value in self.headers.items() if name.lower() not in HOP}
        headers["Host"] = self.upstream.netloc
        headers["Accept-Encoding"] = "identity"
        headers["Authorization"] = f"Bearer {self.key}"
        return headers

    def decode(self, response):
        """Undo a gzip the host applied although it was not asked for."""
        if (response.getheader("Content-Encoding") or "").lower() == "gzip":
            return gzip.GzipFile(fileobj=response)
        return response

    def respond(self, response, row):
        """The status line and headers, then the body: read from the host to its
        end whatever the harness does, since its `usage` comes last."""
        gone = False
        try:
            self.send_response(response.status, response.reason)
            encoding = (response.getheader("Content-Encoding") or "").lower()
            for name, value in response.getheaders():
                if name.lower() not in HOP and not (name.lower() == "content-encoding" and encoding == "gzip"):
                    self.send_header(name, value)  # an encoding not undone here passes with its bytes
            streaming = "text/event-stream" in (response.getheader("Content-Type") or "")
            if streaming:
                self.send_header("Transfer-Encoding", "chunked")
                self.end_headers()
        except OSError:
            gone, streaming = True, "text/event-stream" in (response.getheader("Content-Type") or "")
        if streaming:
            self.stream(response, row, gone)
        else:
            self.buffered(response, row, gone)
        if gone:
            raise ClientGone

    def send(self, piece):
        if piece:
            self.wfile.write(piece)
            self.wfile.flush()

    def chunk(self, piece):
        if piece:
            self.send(f"{len(piece):X}\r\n".encode() + piece + b"\r\n")

    def lines(self, response):
        try:
            yield from self.decode(response)
        except (http.client.HTTPException, OSError) as error:
            raise UpstreamFailed(error) from error

    def stream(self, response, row, gone):
        """Pass an event stream through, keeping its `usage` alone; whether `[DONE]` came.
        Once the harness stops reading, the rest is read and dropped, not passed."""
        done = False
        for line in self.lines(response):
            if line.startswith(b"data:"):
                data = line[5:].strip()
                if data == b"[DONE]":
                    done = True
                else:
                    if self.meter.budget:
                        row.pop("usage", None)  # only the final data event can settle a stream
                    self.note(row, data)
            if not gone:
                try:
                    self.chunk(line)
                except OSError:
                    gone = True
        row["ended"] = "done" if done else "closed"
        if not gone:
            self.send(b"0\r\n\r\n")

    def buffered(self, response, row, gone):
        try:
            data = self.decode(response).read(MAX_BODY + 1)
        except (http.client.HTTPException, OSError) as error:
            raise UpstreamFailed(error) from error
        if len(data) > MAX_BODY:
            raise UpstreamFailed(TooLarge())
        if "json" in (response.getheader("Content-Type") or ""):
            self.note(row, data)
        if self.meter.budget and quota_refusal(row):
            # Before the answer leaves, so that a retry cannot be admitted.
            try:
                self.meter.budget.stop("provider quota")
            except sqlite3.Error:
                pass  # the unreleased reservation still counts against the cap
        row["ended"] = "done"
        if not gone:
            try:
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                if self.command != "HEAD":
                    self.send(data)
            except OSError as error:
                raise ClientGone from error

    @staticmethod
    def note(row, data):
        """Keep a response's `usage` and model, if it has them, from one JSON
        document, and count the bytes it generated: a bound on its tokens when
        the host ends the stream without saying what it used."""
        try:
            document = json.loads(data)
        except ValueError:
            return
        if not isinstance(document, dict):
            return
        if isinstance(document.get("usage"), dict):
            row["usage"] = document["usage"]
        if isinstance(document.get("model"), str):
            row["model"] = document["model"]
        error = document.get("error")
        if isinstance(error, dict) and type(error.get("code")) in (str, int):
            row["error_code"] = str(error["code"])[:16]
        for choice in document.get("choices") or []:
            delta = choice.get("delta") if isinstance(choice, dict) else None
            if not isinstance(delta, dict):
                continue
            generated = [delta.get("content"), delta.get("reasoning_content")]
            calls = delta.get("tool_calls") if isinstance(delta.get("tool_calls"), list) else []
            generated += [(call.get("function") or {}).get("arguments") for call in calls if isinstance(call, dict)]
            row["output_bytes"] += sum(len(text.encode()) for text in generated if isinstance(text, str))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--upstream", required=True, help="the model's API origin, as https://host")
    parser.add_argument("--prefix", required=True, help="the path prefix the forwarded endpoints are under")
    parser.add_argument("--key-file", required=True, help="the credential, read once; it never enters the agent's container")
    parser.add_argument("--meter", required=True, type=Path, help="the directory meter.jsonl is appended in")
    parser.add_argument("--cap", type=int, help="hard ceiling in whole GLM Coding Plan credits")
    parser.add_argument("--bind", default="0.0.0.0")
    parser.add_argument("--port", type=int, default=8080)
    args = parser.parse_args()
    upstream = urlsplit(args.upstream)
    if upstream.scheme != "https" or not upstream.hostname or upstream.path or upstream.query:
        sys.exit("proxy.py: --upstream is an origin, https://host")
    Proxy.upstream = upstream
    Proxy.prefix = args.prefix.rstrip("/")
    Proxy.key = Path(args.key_file).read_text().strip()
    if not Proxy.key:
        sys.exit("proxy.py: the key file is empty")
    if args.cap is not None and (args.upstream.rstrip("/") != "https://api.z.ai"
                                 or Proxy.prefix != "/api/coding/paas/v4"):
        sys.exit("proxy.py: a hard cap needs the priced Z.ai Coding Plan endpoint")
    Proxy.meter = Meter(args.meter, args.cap)
    ThreadingHTTPServer((args.bind, args.port), Proxy).serve_forever()


if __name__ == "__main__":
    main()
