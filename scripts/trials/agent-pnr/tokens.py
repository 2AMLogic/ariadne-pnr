#!/usr/bin/env python3
"""Token use of a run, read from the harness's own session store.

    tokens.py --store DIR (--session ID | --directory PATH)... --since RFC3339 [--until RFC3339] [--json]

`--store` is OpenCode's data directory, the one holding `opencode.db`. It is
opened read-only, and only the `session` and `message` tables are read. Every
assistant turn created in the window is summed by token class and by model.
Plan credits are estimated for the models whose multipliers are known
([`WEIGHTS`](#weights)); a model not there is reported with no estimate.
"""

import argparse
import datetime
import json
import sqlite3
from contextlib import closing

# Per-model multipliers of the Z.ai GLM Coding Plan: input, cached input and
# output tokens, and credits as their weighted sum over 10,000. Read on
# 2026-12-25 at https://docs.z.ai/devpack/overview, which also halves credits
# off-peak; the hours are not stated there, so every estimate here is the
# standard rate, an upper bound.
WEIGHTS = {"glm-5.4": (4.6, 1.1, 16.0)}


def instant(spec):
    return datetime.datetime.fromisoformat(spec.replace("Z", "+00:00")).timestamp() * 1000


def credits(tokens, model):
    """Plan credits of `tokens` on `model`, or None for a model not in WEIGHTS."""
    weights = WEIGHTS.get(model)
    if weights is None:
        return None
    uncached, cached, output = weights
    return (tokens["input"] * uncached + tokens["cache_read"] * cached
            + (tokens["output"] + tokens["reasoning"]) * output) / 10_000


def token_counts(token):
    """Read the component counters. OpenCode's aggregate total may be absent."""
    if not isinstance(token, dict) or not isinstance(token.get("cache"), dict):
        return None
    counts = {
        "input": token.get("input"),
        "cache_read": token["cache"].get("read"),
        "cache_write": token["cache"].get("write"),
        "output": token.get("output"),
        "reasoning": token.get("reasoning"),
    }
    if all(type(value) is int and value >= 0 for value in counts.values()):
        return counts
    return None


def usage(store, sessions, directories, since, until):
    """Tokens of the assistant turns created in [`since`, `until`)."""
    clauses, parameters = [], []
    if sessions:
        clauses.append("s.id in (" + ",".join("?" * len(sessions)) + ")")
        parameters += list(sessions)
    if directories:
        clauses.append("s.directory in (" + ",".join("?" * len(directories)) + ")")
        parameters += list(directories)
    if not clauses:
        raise SystemExit("tokens.py: name --session or --directory")
    which = " and ".join(clauses)
    where, bounds = which, []
    if until:
        where += " and m.time_created < ?"
        bounds.append(instant(until))
    used = dict.fromkeys(("input", "cache_read", "cache_write", "output", "reasoning"), 0)
    by_model, turns, incomplete = {}, 0, 0
    with closing(sqlite3.connect(f"file:{store / 'opencode.db'}?mode=ro", uri=True)) as db:
        db.execute("begin")
        rows = db.execute(
            "select m.data from message m join session s on s.id = m.session_id "
            f"where {where} and m.time_created >= ? order by m.time_created",
            [*parameters, *bounds, instant(since)],
        )
        for (data,) in rows:
            message = json.loads(data)
            if not isinstance(message, dict):
                raise ValueError("OpenCode message data is not an object")
            if message.get("role") != "assistant":
                continue
            token = message.get("tokens")
            turn = token_counts(token)
            if turn is None or not any(turn.values()):
                timestamps = message.get("time")
                completed = isinstance(timestamps, dict) and timestamps.get("completed") is not None
                completed = completed or bool(message.get("finish"))
                if completed or (token and (turn is None or token.get("total"))):
                    incomplete += 1
                continue
            turns += 1
            model = message.get("modelID")
            model = model if isinstance(model, str) and model else "unknown"
            totals = by_model.setdefault(model, dict.fromkeys(used, 0))
            for name, value in turn.items():
                used[name] += value
                totals[name] += value
        found = db.execute(f"select count(*) from session s where {which}", parameters).fetchone()[0]
    return {
        "since": since,
        "until": until,
        "sessions": found,
        "turns": turns,
        "incomplete_turns": incomplete,
        "tokens": used,
        "by_model": by_model,
        "credits": {model: credits(token, model) for model, token in by_model.items()},
    }


def text(report):
    token = report["tokens"]
    lines = [
        f"sessions {report['sessions']}, assistant turns {report['turns']}, {report['since']} to {report['until'] or 'now'}",
        f"input {token['input']}, cache read {token['cache_read']}, cache write {token['cache_write']}, "
        f"output {token['output']}, reasoning {token['reasoning']}",
    ]
    for model, value in report["by_model"].items():
        rate = report["credits"][model]
        lines.append(f"{model}: {value}" + (f", about {rate:.0f} plan credits" if rate is not None else ", no credit estimate"))
    if report["incomplete_turns"]:
        lines.append(f"{report['incomplete_turns']} assistant turns have incomplete token counts")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--store", required=True, help="the directory holding opencode.db")
    parser.add_argument("--session", action="append", default=[], help="a session id; repeatable")
    parser.add_argument("--directory", action="append", default=[], help="a session directory, matched exactly; repeatable")
    parser.add_argument("--since", required=True, help="RFC3339")
    parser.add_argument("--until", help="RFC3339, now by default")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    from pathlib import Path

    report = usage(Path(args.store), args.session, args.directory, args.since, args.until)
    print(json.dumps(report, indent=2) if args.json else text(report))


if __name__ == "__main__":
    main()
