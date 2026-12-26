# Agent place-and-route trial

The harness of the trial in `docs/trials/agent-pnr-protocol.md` (#79): a
container with no network for the agent, a channel that judges each of its
submissions with `ariadne-check` in containers of their own, a supervisor that
stops the agent, and a reading of its token use.
The results are in `docs/trials/agent-pnr-results.md`.

| Script | Runs | Needs |
|---|---|---|
| `trial.py stage --design DESIGN --work DIR --baseline DIR` | host | the work directory `scripts/checker/run.py baseline` wrote |
| `container.sh vendor`, `container.sh papers`, `container.sh build` | host, network | the repository, `papers.json` |
| `container.sh judge-image --repo REPO --commit SHA --vendor DIR --tag TAG` | host, network | `container.sh vendor` |
| `container.sh workspace --work DIR --repo REPO --commit SHA` | host | `trial.py stage` |
| `container.sh start --name NAME --work DIR --image IMAGE --limit SECONDS` | host | the image, the workspace |
| `trial.py supervise`, left running by `container.sh start` | host | `docker` |
| `trial.py judge --work DIR --image JUDGE_IMAGE` | host | `docker`, the judging image, an installed sky130A |
| `container.sh probe --name NAME --work DIR`, `container.sh exec --name NAME -- CMD`, `container.sh stop NAME` | host | the container |
| `trial.py table --work DIR` | host | the ledger |
| `tokens.py --store DIR --session ID --since RFC3339 [--until RFC3339]` | host | OpenCode's data directory, read only |
| `python3 -m unittest discover -s scripts/trials/agent-pnr -p 'test_*.py'` | host | nothing |

```sh
python3 scripts/checker/run.py baseline serv --work /tmp/checker
python3 scripts/trials/agent-pnr/trial.py stage --design serv --work /tmp/trial --baseline /tmp/checker
scripts/trials/agent-pnr/container.sh vendor --repo "$PWD" --out /tmp/agent-pnr-image
cp scripts/trials/agent-pnr/papers.json /tmp/agent-pnr-image/
scripts/trials/agent-pnr/container.sh papers --list scripts/trials/agent-pnr/papers.json --out /tmp/agent-pnr-image/papers
scripts/trials/agent-pnr/container.sh build --context /tmp/agent-pnr-image --tag agent-pnr:START
scripts/trials/agent-pnr/container.sh judge-image --repo "$PWD" --commit START --vendor /tmp/agent-pnr-image --tag agent-pnr-judge:START
scripts/trials/agent-pnr/container.sh workspace --work /tmp/trial --repo "$PWD" --commit START
scripts/trials/agent-pnr/container.sh start --name agent-pnr --work /tmp/trial --image agent-pnr:START --limit 3600 \
    --cap CREDITS --store OPENCODE_DATA --session SESSION
python3 scripts/trials/agent-pnr/trial.py judge --work /tmp/trial --image agent-pnr-judge:START
scripts/trials/agent-pnr/trial.py table --work /tmp/trial
```

`DIR` holds the inputs the judge reads (`inputs/`, with their pins), the
host's snapshot of each submission (`frozen/`, and its record in
`snapshots/`), the scratch of each judging (`judge/`), what the agent sees (`reports/` and `out/`, the two
mounted into the container) and `ledger.jsonl`.

Use a fresh `--work` directory for each run. To recover an interrupted judge,
run `trial.py judge` again with the original directory and image. An unsuccessful
container launch keeps its run directory for inspection.

## Judging

The trial uses the baseline's receipted request, parasitics extracted by
OpenRCX from the submitted DEF, and `ariadne-check` with the pinned OpenROAD,
Yosys and `klt`. L4 uses the DEF checks on every submission. With
`output.gds`, the request's `stack` enables the layout checks for L5. When
OpenRCX fails on a DEF, the report says `spef_missing`.

Every submission stays in the ledger, the refused ones too, with the time it
arrived, how long it took to judge, the digest of each file, the verdict,
each gate with its finding codes and each metric with its value or its
reason.

## Untrusted submissions

A submission is data from the agent. The host reads only `routed.def`,
`output.v` and `output.gds`, through handles that follow no link, up to
512 MiB, 128 MiB and 1 GiB, and judges its own snapshot. Its name is at most
64 letters, digits, `.`, `_` and `-`, and does not end in `.tmp`; a directory
named otherwise is not a submission. The tools that parse it run in the
judging image with no network, no credential, none of the host's environment,
the inputs and PDK read-only, one scratch each, and bounds on memory, CPUs,
processes and file size. The host keeps the ledger and publishes the reports.

A submission the tools cannot finish on gets a report that says so. One that
was snapshotted and not recorded, because `judge` was interrupted, is judged
from that snapshot when `judge` starts again. A `DONE` ID without a score
leaves an incomplete run in the ledger and makes `judge` exit nonzero.

## Stopping

`container.sh start` needs `--limit` and leaves `trial.py supervise` running,
apart from the judge. It stops the container at the limit, at `/out/DONE`, at
`--cap` plan credits counted from the container's start, or when they cannot
be counted: a turn has incomplete counts, a model has no multipliers, or
the meter becomes unreadable. `--grace` (600 seconds) allows time for an
initial session and metered turn to appear. The supervisor records the
stop only once the container is seen not to run; its messages are in
`supervise.log`. The container also ends itself at the limit.

## Tokens

`tokens.py` reads the assistant turns a harness's store holds for a session
and sums them by token class. The store is read with SQLite's read-only mode
and nothing else in it is read. `supervise --cap` uses it: `--store` with
`--session` or `--directory` names where to read.
