# Agent place-and-route trial

The harness of the trial in `docs/trials/agent-pnr-protocol.md` (#79): a
container for the agent with no route but a proxy to one hosted model, a
channel that judges each of its submissions with `ariadne-check` in containers
of their own, a supervisor that stops the agent, and a meter of its token use.
The results are in `docs/trials/agent-pnr-results.md`.

| Script | Runs | Needs |
|---|---|---|
| `trial.py stage --design DESIGN --work DIR --baseline DIR` | host | the work directory `scripts/checker/run.py baseline` wrote |
| `container.sh vendor`, `container.sh papers`, `container.sh agent`, `container.sh build` | host, network | the repository, `papers.json`, `agent.json` |
| `container.sh judge-image --repo REPO --commit SHA --vendor DIR --tag TAG` | host, network | `container.sh vendor` |
| `container.sh workspace --work DIR --repo REPO --commit SHA` | host | `trial.py stage` |
| `container.sh network --name NAME [--remove]` | host | `docker` |
| `container.sh proxy --name NAME --network NET --image IMAGE --upstream URL --prefix PATH --key-file FILE --meter DIR --cap CREDITS` | host | the image, a credential file on the host |
| `container.sh start --name NAME --work DIR --image IMAGE --limit SECONDS [--network NET --agent]` | host | the image, the workspace |
| `trial.py supervise`, left running by `container.sh start` | host | `docker` |
| `trial.py judge --work DIR --image JUDGE_IMAGE` | host | `docker`, the judging image, an installed sky130A |
| `container.sh probe --name NAME --work DIR [--key-file FILE]`, `container.sh exec --name NAME -- CMD`, `container.sh stop NAME` | host | the container |
| `trial.py table --work DIR` | host | the ledger |
| `tokens.py (--store DIR --session ID \| --meter DIR) --since RFC3339 [--until RFC3339]` | host | OpenCode's data directory, or the proxy's |
| `python3 -m unittest discover -s scripts/trials/agent-pnr -p 'test_*.py'` | host | nothing |

The paper build uses `qpdf` on the host to select Elmore's article from the
pinned journal scan. The excerpt pin was made with qpdf 11.9.0. The image
contains 11 PDFs under `/papers`, each named by the digest of its contents.

Without `--network`, the container has no network at all and is worked through
`container.sh exec`: the way of the first pilot. With it, the container joins
the network `container.sh network` made, whose only other member is the proxy,
and with `--agent` it runs the agent itself: one OpenCode run on the brief.

Generate the baseline with the tools recorded in the starting commit's
`docs/checker-baselines.md`. Its request pins the same checker tools as
the judging image.

```sh
start_commit=be16f531c69fe0eeeb3c05d48b67b5a4375ae27c
start_source=$(mktemp -d)
git archive "$start_commit" | tar -x -C "$start_source"
python3 "$start_source/scripts/checker/run.py" baseline serv --work /tmp/checker
python3 scripts/trials/agent-pnr/trial.py stage --design serv --work /tmp/trial --baseline /tmp/checker
scripts/trials/agent-pnr/container.sh vendor --repo "$start_source" --out /tmp/agent-pnr-image
scripts/trials/agent-pnr/container.sh agent --out /tmp/agent-pnr-image/agent
cp scripts/trials/agent-pnr/papers.json /tmp/agent-pnr-image/
scripts/trials/agent-pnr/container.sh papers --list /tmp/agent-pnr-image/papers.json --out /tmp/agent-pnr-image/papers
scripts/trials/agent-pnr/container.sh build --context /tmp/agent-pnr-image --agent --tag agent-pnr:be16f53-papers
scripts/trials/agent-pnr/container.sh judge-image --repo "$PWD" --commit "$start_commit" --vendor /tmp/agent-pnr-image --tag agent-pnr-judge:be16f53
scripts/trials/agent-pnr/container.sh workspace --work /tmp/trial --repo "$PWD" --commit "$start_commit"
scripts/trials/agent-pnr/container.sh network --name run
scripts/trials/agent-pnr/container.sh proxy --name agent-pnr --network agent-pnr-run --image agent-pnr:be16f53-papers \
    --upstream https://api.z.ai --prefix /api/coding/paas/v4 --key-file /elsewhere/key --meter /tmp/trial/meter --cap 134000
scripts/trials/agent-pnr/container.sh start --name agent-pnr --work /tmp/trial --image agent-pnr:be16f53-papers --limit 86400 \
    --network agent-pnr-run --agent --cap 134000 --meter /tmp/trial/meter
scripts/trials/agent-pnr/container.sh probe --name agent-pnr --work /tmp/trial --key-file /elsewhere/key
python3 scripts/trials/agent-pnr/trial.py judge --work /tmp/trial --image agent-pnr-judge:be16f53
python3 scripts/trials/agent-pnr/trial.py table --work /tmp/trial
python3 scripts/trials/agent-pnr/tokens.py --meter /tmp/trial/meter --since RFC3339 --until RFC3339
```

`DIR` holds the inputs the judge reads (`inputs/`, with their pins), the
host's snapshot of each submission (`frozen/`, and its record in
`snapshots/`), the scratch of each judging (`judge/`), what the agent sees (`reports/` and `out/`, the two
mounted into the container), `ledger.jsonl`, the proxy's `meter/meter.jsonl`
and, with `--agent`, `harness/`: what the harness records of its run, which
the agent can write and the cap is never read from.

Use a fresh `--work` directory for each run. To recover an interrupted judge,
run `trial.py judge` again with the original directory and image. An unsuccessful
container launch keeps its run directory for inspection.

## The agent and the model

`container.sh agent` puts the harness into the build context: the binary of
the npm package `agent.json` names, checked against the SHA-256 it pins, as
`papers.json` pins papers. `agent.json` also names the model and gives its
entry of models.dev, which the container cannot reach. `container.sh build
--agent` refuses a binary that is not the pinned one.

With `--agent`, the container runs `agent.sh`: one `opencode run` on the
brief, configured by `OPENCODE_CONFIG_CONTENT`, which the agent's own files do
not override. No sub-agents (`task`) and no web tools; every other tool
allowed without asking; the model reached at `TRIAL_PROXY`. The harness's
directory is `/harness`: its transcript is `harness/agent.log` and its
session store `harness/xdg/data/opencode/opencode.db`. The container ends
when the agent ends or at `--limit`, whichever comes first. `--model` of
`container.sh start` takes another `provider/model`.

The model's credential never enters that container. `container.sh proxy` runs
[`proxy.py`](proxy.py) in a container of its own, on the run's network and on
a second one with a route out, since Docker attaches no container to both the
default bridge and a network of its own. It mounts the key file read-only,
forwards to one host only `POST /chat/completions` and `GET /models` under one
path prefix, adds the credential to each such request, answers 403 to
everything else and passes each response through as it is.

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

For a hard ceiling, pass the same whole-credit `--cap` and host `--meter`
directory to `proxy` and `start`. The proxy creates `budget.sqlite3` in that
directory. A capped network launch checks the proxy on the internal network,
its meter mount and its fresh budget before starting the agent.

The capped proxy admits single text completions for Coding Plan GLM-5.4 with
local function tools. It reserves 692.06016 credits per call, enough for the
full context at the uncached rate and the maximum output, including reasoning.
An overlap needs its own reservation. An unpriced request or insufficient
balance closes admission before the upstream call. Complete usage releases
the unused credits. A cut or ambiguous upstream failure retains the full
charge. A verified following prompt can reduce the cut's input charge.
See the [cap preflight and rate calculation](../../../docs/trials/agent-pnr-results.md#hard-cap-preflight).

`trial.py supervise` stops the agent at the deadline, at `/out/DONE`, or
when the proxy closes admission. The proxy continues reading outstanding
responses after the client stops. The host ledger records the stop reason,
credits and number of bounded turns. If reservations are still outstanding
after 180 seconds, the ledger records unknown settled credits and the known
upper bound. The proxy keeps recording late usage in the meter. A restarted
proxy refuses to reset an existing budget.
`container.sh stop` closes admission as `operator stop` before it stops the
agent. An HTTP 429 whose provider code says the quota or balance is used up, or
the plan expired, closes it as `provider quota` and charges nothing for that
request; any other failure keeps the conservative charge. A settlement that
cannot be written is retried, and no request is admitted meanwhile. The historical pilot meters and
store-based supervisor remain readable with `tokens.py`.

## Tokens

`tokens.py` reads the assistant turns a harness's store holds for a session
and sums them by token class. The store is read with SQLite's read-only mode
and nothing else in it is read. With `--meter`, it reads instead what the
proxy recorded: each response's `usage` as the model's API reports it, put
into the same classes by the same arithmetic OpenCode applies to its store.
The meter holds no prompt, no completion and no header, and it is not in the
agent's container, so the agent cannot change what it spent.
