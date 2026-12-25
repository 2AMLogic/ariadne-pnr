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


def usage(store, sessions, directories, since, until):
    """Tokens of the assistant turns created in [`since`, `until`)."""
    db = sqlite3.connect(f"file:{store / 'opencode.db'}?mode=ro", uri=True)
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
    by_model, turns = {}, 0
    rows = db.execute(
        "select m.data from message m join session s on s.id = m.session_id "
        f"where {where} and m.time_created >= ? order by m.time_created",
        [*parameters, *bounds, instant(since)],
    )
    for (data,) in rows:
        message = json.loads(data)
        if message.get("role") != "assistant":
            continue
        token = message.get("tokens") or {}
        if not token.get("total"):
            continue
        turn = {
            "input": token.get("input", 0),
            "cache_read": (token.get("cache") or {}).get("read", 0),
            "cache_write": (token.get("cache") or {}).get("write", 0),
            "output": token.get("output", 0),
            "reasoning": token.get("reasoning", 0),
        }
        turns += 1
        model = message.get("modelID") or "unknown"
        for name, value in turn.items():
            used[name] += value
            by_model.setdefault(model, dict.fromkeys(used, 0))[name] += value
    found = db.execute(f"select count(*) from session s where {which}", parameters).fetchone()[0]
    return {
        "since": since,
        "until": until,
        "sessions": found,
        "turns": turns,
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
