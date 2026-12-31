import http.client
import http.server
import json
import socket
import sys
import tempfile
import threading
import time
import unittest
from contextlib import closing
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import proxy  # noqa: E402
import tokens  # noqa: E402

PREFIX = "/api/coding/paas/v4"
STREAM = (b'data: {"id":"c1","model":"glm-5.4","choices":[{"delta":{"content":"he"}}]}\n\n'
          b'data: {"id":"c1","model":"glm-5.4","choices":[{"delta":{"content":"llo"},"finish_reason":"stop"}],'
          b'"usage":{"prompt_tokens":1200,"completion_tokens":40,"total_tokens":1240,'
          b'"prompt_tokens_details":{"cached_tokens":1000},"completion_tokens_details":{"reasoning_tokens":12}}}\n\n'
          b'data: [DONE]\n\n')
# The stream without its last two events: the host ends it without the usage.
CUT = (b'data: {"id":"c1","model":"glm-5.4","choices":[{"delta":{"content":"he"}}]}\n\n'
       b'data: {"id":"c1","model":"glm-5.4","choices":[{"delta":{"content":"llo"}}]}\n\n')
USAGE = {"prompt_tokens": 1200, "completion_tokens": 40, "total_tokens": 1240,
         "prompt_tokens_details": {"cached_tokens": 1000}, "completion_tokens_details": {"reasoning_tokens": 12}}


class Model(http.server.BaseHTTPRequestHandler):
    """The model's host, as the proxy is allowed to see it: one path prefix."""
    seen = []

    def log_message(self, *args):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        Model.seen.append({"path": self.path, "authorization": self.headers.get("Authorization"),
                           "host": self.headers.get("Host"), "accept_encoding": self.headers.get("Accept-Encoding"),
                           "body": json.loads(body)})
        if not self.path.startswith(PREFIX):
            return self.send_error(404)
        if self.path.endswith("/models"):
            self.reply(json.dumps({"data": [{"id": "glm-5.4"}]}).encode())
        elif self.headers.get("X-Model-Mode") == "refuse":
            self.reply(json.dumps({"error": {"message": "rate limited"}}).encode(), status=429)
        elif self.headers.get("X-Model-Mode") == "drop":
            self.close_connection = True
        elif self.headers.get("X-Model-Mode") == "cut":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(CUT)
            self.wfile.flush()
        elif json.loads(body).get("stream"):
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(STREAM)
            self.wfile.flush()
        else:
            self.reply(json.dumps({"id": "c2", "model": "glm-5.4", "usage": USAGE, "choices": []}).encode())

    def do_GET(self):
        Model.seen.append({"path": self.path, "authorization": self.headers.get("Authorization")})
        self.reply(json.dumps({"data": [{"id": "glm-5.4"}]}).encode())

    def reply(self, data, status=200):
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Proxy(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.meter = Path(self.temp.name)
        Model.seen = []
        upstream = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.upstream = f"http://127.0.0.1:{upstream.server_port}"
        proxy.Proxy.upstream = mock.Mock(hostname="model.example", port=None, netloc="model.example")
        proxy.Proxy.prefix = PREFIX
        proxy.Proxy.key = "the credential"
        proxy.Proxy.meter = proxy.Meter(self.meter)
        proxy.Proxy.connect = lambda handler: http.client.HTTPConnection("127.0.0.1", upstream.server_port, timeout=30)
        gate = http.server.ThreadingHTTPServer(("127.0.0.1", 0), proxy.Proxy)
        for server in (upstream, gate):
            threading.Thread(target=server.serve_forever, daemon=True).start()
            self.addCleanup(server.server_close)
            self.addCleanup(server.shutdown)
        self.port = gate.server_port

    def request(self, method, path, body=None, **headers):
        """One request on a connection of its own: a refusal closes the connection."""
        document = json.dumps(body).encode() if isinstance(body, dict) else body
        with closing(http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)) as gate:
            gate.request(method, path, document, headers)
            response = gate.getresponse()
            return response, response.read()

    def rows(self, count=None):
        """The meter's rows. The proxy writes a row once its response is complete,
        which can be after the client has read it: wait for `count` rows, or for the first."""
        deadline = time.monotonic() + 5
        while True:
            path = self.meter / "meter.jsonl"
            rows = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
            rows = [row for row in rows if row.get("event") != "start"]  # the ends alone
            if len(rows) >= (count or 1) or time.monotonic() > deadline:
                return rows
            time.sleep(0.02)

    def meter_lines(self):
        path = self.meter / "meter.jsonl"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def test_a_stream_passes_through_unchanged_and_is_metered(self):
        response, data = self.request("POST", PREFIX + "/chat/completions",
                                      {"model": "glm-5.4", "stream": True, "messages": []}, **{"Content-Type": "application/json"})
        self.assertEqual((response.status, data), (200, STREAM))
        self.assertIn("text/event-stream", response.getheader("Content-Type"))
        row, = self.rows()
        self.assertEqual(row["usage"], USAGE)
        self.assertEqual((row["turn"], row["event"], row["ended"], row["status"], row["model"], row["overlap"]), (True, "end", "done", 200, "glm-5.4", 0))
        start, end = self.meter_lines()
        self.assertEqual((start["event"], start["id"], end["id"]), ("start", 1, 1))
        self.assertLessEqual(start["at"], end["at"])
        self.assertEqual(row["request"], {"model": "glm-5.4", "stream": True})
        self.assertEqual(row["request_bytes"], len(json.dumps({"model": "glm-5.4", "stream": True, "messages": []}).encode()))
        self.assertEqual(row["output_bytes"], len("hello"))
        self.assertEqual(row["path"], PREFIX + "/chat/completions")
        self.assertNotIn("credential", json.dumps(row))

    def test_the_credential_is_added_by_the_proxy_alone(self):
        self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": True}, Authorization="Bearer mine")
        seen, = Model.seen
        self.assertEqual(seen["authorization"], "Bearer the credential")
        self.assertEqual(seen["host"], "model.example")
        self.assertEqual(seen["accept_encoding"], "identity")

    def test_a_buffered_response_is_metered_and_untouched(self):
        response, data = self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": False})
        self.assertEqual(json.loads(data)["usage"], USAGE)
        self.assertEqual(response.getheader("Content-Length"), str(len(data)))
        row, = self.rows()
        self.assertEqual((row["ended"], row["usage"]), ("done", USAGE))

    def test_what_is_not_a_turn_is_passed_and_counted_as_none(self):
        response, data = self.request("GET", PREFIX + "/models")
        self.assertEqual((response.status, json.loads(data)["data"]), (200, [{"id": "glm-5.4"}]))
        row, = self.rows()
        self.assertEqual((row["turn"], row["status"], "usage" in row), (False, 200, False))

    def test_another_path_is_refused_and_recorded(self):
        refused = [("POST", path) for path in (
            "/v1/chat/completions", PREFIX + "other/chat/completions", "/api/paas/v4/chat/completions",
            # Out of the prefix again, plain or escaped, whatever the path ends in.
            PREFIX + "/../../../v1/account/keys", PREFIX + "/..%2f..%2fv1/billing",
            PREFIX + "/%2e%2e/%2e%2e/chat/completions", PREFIX + "/../v4/chat/completions",
            # Under the prefix, but no endpoint the meter knows the cost of.
            PREFIX + "/videos/generations", PREFIX + "/messages", PREFIX + "/x/chat/completions",
            PREFIX + "/chat/completions?x=1")]
        refused += [("GET", PREFIX + "/chat/completions"), ("POST", PREFIX + "/models")]
        for method, path in refused:
            with self.subTest(method=method, path=path):
                response, data = self.request(method, path, {"model": "glm-5.4"})
                self.assertEqual(response.status, 403)
                self.assertEqual(json.loads(data)["error"]["type"], "proxy_refused")
        self.assertEqual(Model.seen, [])
        self.assertEqual([(r["refused"], "turn" in r) for r in self.rows(len(refused))],
                         [("not one of the model's endpoints", False)] * len(refused))

    def test_a_tunnel_is_refused(self):
        with socket.create_connection(("127.0.0.1", self.port), timeout=30) as tunnel:
            tunnel.sendall(b"CONNECT github.com:443 HTTP/1.1\r\nHost: github.com:443\r\n\r\n")
            answer = tunnel.recv(4096)
        self.assertTrue(answer.startswith(b"HTTP/1.1 403"), answer)
        self.assertEqual(self.rows()[0]["refused"], "tunnels are not the model's API")
        self.assertEqual(Model.seen, [])

    def test_the_models_refusal_passes_with_its_status_and_no_usage(self):
        response, data = self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": True},
                                      **{"X-Model-Mode": "refuse"})
        self.assertEqual((response.status, json.loads(data)["error"]["message"]), (429, "rate limited"))
        row, = self.rows()
        self.assertEqual((row["status"], "usage" in row, row["turn"]), (429, False, True))

    def test_a_stream_the_host_cuts_is_recorded_as_its_failure(self):
        response, data = self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": True},
                                      **{"X-Model-Mode": "drop"})
        self.assertEqual((response.status, json.loads(data)["error"]["type"]), (502, "proxy_upstream"))
        row, = self.rows()
        self.assertEqual((row["ended"], "usage" in row, row["error"]), ("upstream", False, "RemoteDisconnected"))

    def test_a_harness_that_leaves_after_the_usage_keeps_the_turn_whole(self):
        # The client closes the connection as it reads `[DONE]`: the ending is the host's, not the client's.
        response, data = self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": True})
        self.assertEqual((response.status, data), (200, STREAM))
        row, = self.rows()
        self.assertEqual((row["ended"], row["usage"]), ("done", USAGE))

    def test_a_stream_the_host_ends_without_its_usage_keeps_what_it_generated(self):
        self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": True}, **{"X-Model-Mode": "cut"})
        row, = self.rows()
        self.assertEqual((row["status"], row["ended"], "usage" in row, row["output_bytes"]), (200, "closed", False, len("hello")))
        self.assertNotIn("the credential", json.dumps(row))

    def test_turns_in_flight_are_counted(self):
        meter = proxy.Proxy.meter
        body = b'{"model":"glm-5.4","messages":[{"role":"user","content":"hello"}]}'
        self.assertEqual([meter.enter(body), meter.enter(body)], [(1, 0, None), (2, 1, None)])
        for turn, overlap in ((1, 0), (2, 1)):
            meter.finish(body, {"id": turn, "overlap": overlap, "status": 200})
        self.assertEqual((meter.enter(body), meter.in_flight), ((3, 0, None), 1))

    def test_a_following_prompt_revises_only_the_cut_turn_input(self):
        messages = [{"role": "user", "content": "private prompt" * 200}]
        body = {"model": "glm-5.4", "messages": messages, "stream": True}
        self.request("POST", PREFIX + "/chat/completions", body, **{"X-Model-Mode": "cut"})
        cut, = self.rows()
        since = "2000-01-01T00:00:00Z"
        self.assertEqual(tokens.metered(self.meter, since, None)["tokens"]["input"], cut["request_bytes"])

        followup = {**body, "messages": messages + [{"role": "assistant", "content": "hello"}]}
        self.request("POST", PREFIX + "/chat/completions", followup)
        self.assertEqual(self.rows(2)[1]["extends_cut_turn"], cut["id"])
        report = tokens.metered(self.meter, since, None)
        self.assertEqual((report["bounded_turns"], report["turns"]), (1, 1))
        self.assertEqual(report["tokens"]["input"], 1200 + 200)
        self.assertEqual(report["tokens"]["cache_read"], 1000)
        self.assertEqual(report["tokens"]["output"], len("hello") + 28)
        self.assertNotIn("private", (self.meter / "meter.jsonl").read_text())

    def test_prompt_identity_accepts_retries_and_rejects_changed_context(self):
        messages = [{"role": "user", "content": "instructions"}, {"role": "tool", "content": "result"}]
        request = {"model": "glm-5.4", "messages": messages}
        cut = proxy.prompt_prefix(json.dumps(request))
        self.assertIsNotNone(cut)
        self.assertEqual(proxy.prompt_prefix(json.dumps(request, indent=2), cut[0]), cut)
        for changed in ({"messages": messages[:1]}, {"messages": [messages[1]] + messages},
                        {"messages": messages + [{"role": "system", "content": "replacement"}]},
                        {"tools": []}, {"model": "other"}):
            with self.subTest(changed=changed):
                self.assertNotEqual(proxy.prompt_prefix(json.dumps({**request, **changed}), cut[0]), cut)
        for setting in ({"truncation": "auto"}, {"thinking": {"clear_thinking": True}}):
            cut_request = {**request, **setting}
            cut = proxy.prompt_prefix(json.dumps(cut_request))
            extended = {**cut_request, "messages": messages + [{"role": "user", "content": "more"}]}
            self.assertIsNone(proxy.prompt_prefix(json.dumps(extended), cut[0]))

    def test_the_credential_never_enters_the_record(self):
        self.request("POST", PREFIX + "/chat/completions", {"model": "glm-5.4", "stream": False})
        self.request("POST", "/elsewhere", {"model": "glm-5.4"})
        self.assertEqual(len(self.rows(2)), 2)
        self.assertNotIn("the credential", (self.meter / "meter.jsonl").read_text())

if __name__ == "__main__":
    unittest.main()
