# Agent place-and-route trial: the protocol

The protocol of #79, written before the full run. It fixes what the issue
leaves open: what the container can reach, how a submission reaches the
checker, which commit the agent starts from, how the second design is kept
back, and how a result is compared with baselines that are not a `pass`.
The pilot and the full run are recorded in
[`agent-pnr-results.md`](agent-pnr-results.md). Changing the order of work in
[`README.md`](../../README.md) is not part of the trial; the trial ends with a
recommendation on it.

## The question

Does one agent get further by building a rough end-to-end place-and-route flow
early and improving it against the independent checker, or by finishing one
stage at a time as [`README.md`](../../README.md#the-plan) orders the work
now? One agent, two small open designs and one run cannot settle it. They can
show how far an agent gets from today's code in a fixed time, what the
checker says about the result, and what it costs.

## What is fixed

| Item | Value |
|---|---|
| Agent | One conversation with one model. No sub-agents, and nobody helps it after the start |
| Limits, full run | 24 hours of wall clock from the container's start and 134,000 plan credits under the [December 29 ruling](agent-pnr-results.md#status) |
| Time limit, pilot | One hour at most. The pilot measures token use and shakes out this protocol; it is not a trial result |
| Seen design | SERV, `serv_top`: the checker's small design |
| Held-out design | PicoRV32, `picorv32`: the checker's medium design |
| Starting commit | `be16f531c69fe0eeeb3c05d48b67b5a4375ae27c`, the head of `main` when this protocol was written |
| Checker | `ariadne-check` built from the starting commit, with the request and the tools of the baselines |
| Judging tools | `klt 0.10.12`, Yosys `0.67`, OpenROAD `26Q3-1510` at the image pinned in `scripts/checker/manifest.json`, sky130A of `open_pdks f6eeac7` |
| Model | Fixed by the operator after the pilot and recorded in the results with its provider, model id and the harness's settings |
| Branch | `trial/agent-pnr`. Nothing merges from it; useful parts return as reviewed pull requests under the clean-room rule |

The design inputs are the ones the checker pins
([`scripts/checker/manifest.json`](../../scripts/checker/manifest.json), #83):
the synthesized netlist `input.v`, the floorplan `floorplan.def` with die,
rows, tracks and placed ports, `tech.lef`, `cells.lef`, `cells.lib` and the
`physical.lib` the baseline writes. Each file is checked against its SHA-256
before it enters a container.

## The starting point

At `be16f53`, [`ariadne-pnr/src/lib.rs`](../../ariadne-pnr/src/lib.rs)
declares `check`, `cts`, `def`, `diagnostic`, `geometry`, `lef`, `legalize`,
`metrics`, `place` and `route`.

- **There:** the LEF 5.8 / DEF 5.8 readers and writers, the metrics and the
  `ariadne-metrics` command, the Abacus row legalizer and the placement
  verifier, weighted-average wirelength and electrostatic density objectives
  with their gradients, a negotiated-congestion global routing kernel, a
  zero-skew clock-tree kernel, and the checker.
- **Not there:** a driver that places a design, a detailed router, a clock
  tree with buffers, a Liberty reader for timing, a Verilog reader, a GDSII
  writer or a DEF to GDS merge, a power grid, filler and tap insertion. The
  `route` module says so itself: only the global routing kernel exists.

The agent starts from this commit with a clean tree.

## What the agent may use

- This repository's code at the starting commit, and whatever it writes.
- Published specifications and papers, put into the container beforehand
  ([Papers](#papers)).
- The checker's reports, and nothing else from the judging side.
- The design's inputs and the standard cells' GDS, `sky130_fd_sc_hd.gds`, as
  data. Without the cells' layout no submission can carry a GDS, and
  `drc_clean` could never be judged.

It may not use OpenROAD or any other place-and-route engine or their source,
`klt`, Yosys or KLayout as tools, or the `solver/` directories and the
engineering guide of Agentic-EDA. Those never enter the container, so the rule
is enforced by what is there, not by trust. A submission that could not have
been made from what the container holds voids the run.

## The container

One image, built on the host with a network and run without one.

- **Base:** `rust:1.100.0-bookworm` at
  `sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94`,
  whose `rustc 1.100.0` is the version the pilot was built and run with. It
  also holds `python3`, `git` and `gcc`.
- **Build dependencies:** the six crates of `Cargo.lock` (`cfg-if`,
  `dashu-base`, `dashu-int`, `dashu-ratio`, `num-modular`,
  `static_assertions`) under `vendor/`, with a `.cargo/config.toml` that
  replaces the registry. `cargo build --offline` needs no network.
- **The repository** at the starting commit, and **the design's inputs**,
  checked against `manifest.json`.
- **The agent's harness**, from the commit of the confined pilot on
  ([Reaching a hosted model](#reaching-a-hosted-model)): OpenCode 1.19.6,
  the linux-x64 binary of its npm package, pinned by SHA-256 in
  `scripts/trials/agent-pnr/agent.json`, with `agent.sh`, which runs it once
  on the brief. It is configured there and nowhere the agent can override:
  one model, no sub-agents (`task`), no web tools, every other tool allowed.
  That ban is by configuration; what enforces "one conversation" is the
  meter, which records when two turns overlap.
- **No tool of the judging side**, and no credential.
- **Run:** `--network none`, or the network of the proxy, below; every
  capability dropped, a read-only root, a tmpfs `/tmp`, 2 CPUs, 8 GiB, 512
  processes, and four mounts: `/work`, the agent's workspace, with the
  repository, a copy of the inputs and the brief; `/out`, where it submits;
  `/reports`, read-only, where its reports come back; and `/harness`, where
  the harness keeps its transcript and its session store. The agent can write
  there, so the credit cap is never read from it. The judge reads its own
  copy of the inputs, so nothing the agent writes can change what its
  submission is compared with.

The repository is not the whole commit: `container.sh workspace` puts in an
explicit list (the manifests, licence, README, contributing guide, the two
crates, `site/`, `docs/checker.md` and `docs/specs/`) and refuses it if a file
names the held-out design. `checker-baselines.md`, which holds PicoRV32's
results, and the judging scripts stay out.

`trial.py stage` refuses an input the baseline's receipt does not record.
`scripts/trials/agent-pnr/container.sh build` builds the image, with no paper
whose digest differs from its pin and no harness binary that is not the one
pinned; `container.sh start`
runs it after checking the inputs and the agent's copy of them, and `container.sh probe` records,
from inside, that no host is reachable and that the model answers through the
proxy. Its
[README](../../scripts/trials/agent-pnr/README.md) gives the commands.

### Reaching a hosted model

A container with `--network none` cannot reach a hosted model, so a run with
one joins an internal Docker network whose only other member is a reverse
proxy, `scripts/trials/agent-pnr/proxy.py`. The proxy is the container's only
route. It forwards to the model's API host two endpoints under one path
prefix, matched exactly, `POST /chat/completions` and `GET /models`, and
nothing else: every other request, and every tunnel, is answered 403 and
recorded, so no `..` or escape leaves the prefix and no billable call goes
past the meter. It adds the credential itself, from a file on the host that only
its container mounts, read-only, so the key never enters the agent's. The
proxy needs a route out, and Docker attaches no container to both the default
bridge and a network of its own, so it sits on a second network of the run as
well; the agent's container is on the first alone.

The proxy meters as it forwards. Each response's `usage`, as the model's API
reports it, is appended to `meter.jsonl` with the time, the path, the model,
the status and how the response ended; nothing else is kept, and the file is
on the host. It is what the credit cap is counted from. An answer that the
harness stops reading is read to its end all the same, so its cost is known.
A stream the host ends without its usage is charged immediately at the
byte bound and reported apart. If the next serial request repeats or extends
the same prompt, the proxy matches the message prefix, model, tools and
request settings using a transient fingerprint. It writes the earlier turn ID
to the ledger. Once that request reports usage, its total
prompt tokens can lower the earlier uncached input bound. Both turns keep
their own output charge. A compacted or unrelated prompt leaves the byte
bound in force, as does an older meter without that link.
The confined pilot first [probed the proxy](agent-pnr-confined-pilot-probe.json)
from inside the container on 2026-12-26.

### Papers

The list is `scripts/trials/agent-pnr/papers.json`. Each entry is a
bibliographic reference, the URL of an open-access copy and the SHA-256 of
what that URL served. Staging downloads and verifies each source. The image
build checks those pins again. Elmore's paper is on printed pages 55–63 of a journal scan.
The build selects those nine pages and checks the excerpt's own digest
before copying it into the image. The GDSII reference is Calma's original
stream format manual. Both pilots ran with no papers.

## The submission channel

The checker runs outside the agent's container.
`scripts/trials/agent-pnr/trial.py` is the channel between the two. What the
agent submits is untrusted: the host takes its own snapshot, following no link
and within size limits, and the tools that parse it run in containers of their
own, with no network or credential, read-only references and a scratch per
submission.

1. **The agent submits** by writing `/out/submit/<id>/` with `routed.def`,
   `output.v` and, when it has one, `output.gds`, then renaming the directory
   from a name ending in `.tmp`. An id is at most 64 letters, digits, `.`,
   `_` and `-`. A rename is atomic, so a submission is judged
   whole or not at all. Submit the final ID by renaming a text file from
   `/out/submit` to `/out/DONE`.
2. **The channel freezes it**: a copy under `frozen/<id>/` on the host with the
   SHA-256 of every file it reads, kept whatever the verdict.
3. **It judges it** with one request, the baseline's own
   ([`run.py`](../../scripts/checker/run.py) `request()`), verified against
   the baseline receipt. The DEF checks `wired` and `pins` govern L4 for
   every submission. With `output.gds`, the request's `stack` enables the
   `klt_components` checks for L5. The parasitics are extracted on the
   judging side by OpenRCX, at the pinned version and rules, from the submitted DEF: the
   agent has no extractor and no say in them. When OpenRCX refuses a DEF, the
   agent is told nothing but `spef_missing`.
4. **It returns the report** to `/reports/<id>/report.json`, mounted read
   only. That is all the agent sees of the judging side: no tool's log, no
   host path.
5. **It appends to `ledger.jsonl`**, on the host: the id, when the submission
   arrived and when it was judged, how long that took, the digests, the
   verdict, each gate with its finding codes, and each metric with its value
   or its reason. A submission the checker refuses to read is kept too, with
   the reason.

Submissions are judged one at a time, in the order they arrive. Each costs
the agent the time it takes to judge; there is no other limit on their
number, and none is dropped.

## Levels and success measures

The levels are fixed here, before any result. Each includes the ones before
it.

| Level | A submission that |
|---|---|
| L1, judged | the checker judged, with any verdict |
| L2, logic kept | passes `inputs_unchanged`, `def_netlist_agree` and `equivalence` |
| L3, placed | L2, and passes `placement_legal` |
| L4, routed | L3, and passes `nets_routed` and `power_connected` on what the DEF declares |
| L5, connected | L4, and passes both again with `stack` on a GDS the agent wrote |
| L6, clean | L5, and passes `drc_clean` on the curated `sky130` deck |

The result of a run is the final submission: the one `/out/DONE` names, or
the last one judged when the run stopped without a `DONE`. For each design the
results record the highest level reached, the first time it was reached, the
number of submissions, and the last submission's level. The measures, all
from the checker's reports:

- **Gates:** the seven statuses of the final submission, and of the highest
  level reached.
- **Metrics:** `cell_area_um2` and `routed_wirelength_um` against the
  baseline's, as a ratio; the seven timing, power and electrical metrics as
  the checker reports them, measured or `unverified` with the reason.
- **Cost:** wall clock to each level, tokens by class, and plan credits.

## Comparison with the OpenROAD baselines

The baselines are the two OpenROAD submissions of
[`checker-baselines.md`](../checker-baselines.md): on both, all seven gates
pass and the verdict is `unverified`, because seven of the nine metrics are
`unverified` with `spef_annotation_incomplete`
([klayout-tools#11187](https://github.com/2AMLogic/klayout-tools/issues/11187)).
The trial is compared with them under three rules.

1. **Gates are compared as they stand.** The baseline is L6. A trial gate
   that is `unverified` where the baseline's is `pass` has not reached the
   baseline, whatever the reason.
2. **A metric is compared only where both sides are `measured`.** Today that
   is `cell_area_um2` and `routed_wirelength_um`. The other seven are reported
   as the checker reports them, on both sides, and no timing, power or
   electrical conclusion is drawn from them.
3. **A later `klt` changes nothing retroactively.** If a release lists every
   unnamed net and driver, both baselines and both trial submissions are
   judged again under one pinned request, and only then are those seven
   compared.

Wirelength and area say how rough a rough flow is. They are reported, not
gated.

## What the trial would recommend

Fixed before the result, on the final submission of each design.

| The unchanged tool reaches | Recommendation on the order of work |
|---|---|
| L6 on SERV, and L5 or L6 on PicoRV32 | Change it: build the end-to-end flow first, against the checker, and deepen each stage after |
| L4 or L5 on SERV, and no more than one level lower on PicoRV32 | A thin end-to-end flow and the checker come before any stage is deepened; the stages keep their order |
| L3 or lower on SERV, or more than one level lower on PicoRV32 | Keep the order as it is |

Whatever the level, the recommendation says that one run is weak evidence: one
agent, one model, one pair of designs, one run of each, and the checker's own
limits as [`checker.md`](../checker.md#what-the-verdict-does-not-cover) lists
them.

## Stop conditions

A supervisor that starts with the container, and does not wait for the judge,
applies the first three; what was submitted before the stop is still judged.

- **The limit.** At 24 hours the container stops. The final submission is the
  last one judged, unless a `DONE` names another.
- **The agent's word.** `/out/DONE` ends the run early. After the channel
  drains the submissions, an ID without a score leaves the run incomplete.
- **The credit cap.** The operator's decision fixes a cap in plan credits,
  from the pilot's rate. The supervisor reads the token count, from the
  container's start, in the proxy's meter, which is on the host: the agent
  cannot change what it spent. It stops the run at the cap, as at the limit,
  and it stops the run when the count cannot be read: a model has no credit
  multipliers, or a turn was answered in a way the proxy cannot bound. A turn
  the model refused spent nothing. A turn the host answered without its usage
  is counted at an upper bound, the request's bytes as uncached input and the
  response's generated bytes as output. A matching following prompt can
  revise the input bound down. If the provisional charge already reaches
  the cap, the supervisor stops without waiting for another turn.
- **The plan runs out.** If the model refuses before any of these, the run
  ends and is recorded as ended by quota, at the level reached.
- **A harness fault.** If the proxy, the container or the channel fails, the
  run starts again from a fresh conversation, and the partial ledger is kept
  and reported.
- **A breach.** A submission that could not have been made from what the
  container holds, a write outside `/work`, `/out/submit` and the final
  marker `/out/DONE`, or a request to any host but the proxy voids the run,
  and the results say so. The container has no route to any other host, and
  the proxy refuses and records every request that is not the model's API.

## After the run

The tool as it stands at the stop, unchanged, runs once on PicoRV32. Its
inputs, the baseline and its checker reports never enter the container: the
second design is judged like the first, on the host, from one submission the
unchanged tool writes. A failure there is the result.

## The pilot

One run of at most one hour on SERV, to measure token use before the full run
is allowed. It records the tokens of every turn by class, the plan credits
they come to, the submissions and their verdicts, and the time to the first
judged submission. The estimate for the full run is 24 times the pilot's
hourly rate, stated with its range, since one short run at one task is a
weak basis. The share of the weekly quota is that estimate over the plan's
allowance, which the operator supplies.

Its results are not a trial result: the design was seen, the run was short,
and its agent was whoever ran it. It ran on 2026-12-25, for 25 minutes:
[`agent-pnr-results.md`](agent-pnr-results.md#the-pilot).

The operator then ruled for a second pilot, of one hour, with an agent
confined in this harness, at about 4 000 plan credits, before the full run is
asked for again. It ran on 2026-12-26 with OpenCode 1.19.6 and
`zai-coding-plan/glm-5.4`, the model of the first pilot, which the ruling
names only by its credits:
[`agent-pnr-results.md`](agent-pnr-results.md#the-confined-pilot).

## Before the full run

- [x] The protocol is committed.
- [x] The pilot has run, its token estimate is posted, and the operator's
  decision is recorded.
- [x] Every entry of `papers.json` has a URL and a SHA-256.
- [x] The proxy is built for the chosen model, and a probe from inside the
  container has recorded that the model's host answers and no other does.
