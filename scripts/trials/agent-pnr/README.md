# Agent place-and-route trial

The harness of the trial in `docs/trials/agent-pnr-protocol.md` (#79): a
container with no network for the agent, a channel that judges each of its
submissions on the host with `ariadne-check`, and a reading of its token use.
The results are in `docs/trials/agent-pnr-results.md`.

| Script | Runs | Needs |
|---|---|---|
| `trial.py stage --design DESIGN --work DIR --baseline DIR` | host | the work directory `scripts/checker/run.py baseline` wrote |
| `container.sh vendor`, `container.sh papers`, `container.sh build` | host, network | the repository, `papers.json` |
| `container.sh workspace --work DIR --repo REPO --commit SHA` | host | `trial.py stage` |
| `container.sh start --name NAME --work DIR --image IMAGE` | host | the image, the workspace |
| `trial.py judge --work DIR --checker PATH` | host | `klt`, `yosys`, `docker` with the pinned OpenROAD image, an installed sky130A |
| `container.sh probe`, `container.sh exec`, `container.sh stop` | host | the container |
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
scripts/trials/agent-pnr/container.sh workspace --work /tmp/trial --repo "$PWD" --commit START
cargo build --release -p ariadne-pnr --bin ariadne-check
scripts/trials/agent-pnr/container.sh start --name agent-pnr --work /tmp/trial --image agent-pnr:START
python3 scripts/trials/agent-pnr/trial.py judge --work /tmp/trial --checker target/release/ariadne-check
scripts/trials/agent-pnr/trial.py table --work /tmp/trial
```

`DIR` holds the inputs the judge reads (`inputs/`, with their pins), the
submissions as the agent wrote them (`frozen/`), the directory of each
judging (`judge/`), what the agent sees (`reports/` and `out/`, the two
mounted into the container) and `ledger.jsonl`.

## Judging

Each submission is judged as the baselines are: the request of
`run.py`, the parasitics extracted by OpenRCX from the submitted DEF in the
pinned OpenROAD image, and `ariadne-check` on the host. A submission with an
`output.gds` gets the baseline's request as it stands. One without is judged
by the same request without `stack`, so that its two layout gates say what the
DEF declares; it cannot reach L5. When OpenRCX fails on a DEF, the agent is
not told why: the report says `spef_missing`.

Every submission stays in the ledger, the refused ones too, with the time it
arrived, how long it took to judge, the digest of each file, the verdict,
each gate with its finding codes and each metric with its value or its
reason.

## Tokens

`tokens.py` reads the assistant turns a harness's store holds for a session
and sums them by token class. The store is read with SQLite's read-only mode
and nothing else in it is read. `judge --cap` uses it to stop the container
when a run has spent a number of plan credits: `--store`, `--session` and
`--container` name where to read and what to stop.
