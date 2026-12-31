# Agent place-and-route trial: results

The operator approved a 24-hour confined SERV run with a hard cap of 134,000
plan credits once the meter revision and paper pins land. This page records
the two pilots run under the [trial protocol](agent-pnr-protocol.md).

## Status

| Step | State |
|---|---|
| Protocol committed | Yes, at `036a61d` on `feature/issue-79`, before the pilot |
| Pilot run, token estimate posted | Yes, 2026-12-25; [below](#token-use) |
| Confined pilot run, credit rate and progress posted | 2026-12-26, one hour in the real harness at a cap of 4 000 credits; [below](#the-confined-pilot) |
| Operator's decision | [December 29 ruling](https://github.com/2AMLogic/ariadne-pnr/issues/79#issuecomment-8198200263), `tighten-then-run`. Land the revised cut-turn bound and paper pins, then run SERV for up to 24 hours at 134,000 credits. |
| Proxy built and probed | 2026-12-26, for `zai-coding-plan/glm-5.4`; [the probe](agent-pnr-confined-pilot-probe.json) |
| Full run, second design, comparison, recommendation | Not started |

## Calibration: the baseline through the channel

Before the pilot, the channel judged the OpenROAD SERV baseline itself, as
the agent would have submitted it. The verdict is `unverified`, all seven
gates pass, the level is L6, `cell_area_um2` is 8524.4256 and
`routed_wirelength_um` 26279.735: the figures of
[`checker-baselines.md`](../checker-baselines.md). It took 83 s. The SPEF the
channel extracted from the DEF holds 739 nets, as the baseline's own does, and
the same total capacitance to ten digits; the two files differ in their date
and in the order and spelling of their net names.

## The pilot

| Item | Value |
|---|---|
| Design | SERV, `serv_top` |
| Agent | The session that wrote this protocol: OpenCode 1.19.6 with `glm-5.4`, on a Z.ai GLM Coding Plan |
| How it worked | Through `container.sh exec` into the trial's image, `agent-pnr:be16f53-nopapers`, built with `--no-papers` |
| Container | `--network none`; a probe from inside found `1.1.1.1`, `github.com`, `static.crates.io` and `pypi.org` all unreachable |
| Start and end | 18:29:58Z to 18:54:39Z: 24 min 41 s, ended by `/out/DONE` |
| Limit | 45 minutes, fixed before the start from the session's remaining budget; under the protocol's hour |
| Judging | On the host, `ariadne-check` from `036a61d`, whose checker is the starting commit's |
| Host | A shared 16-vCPU host |

The ledger records `/out/DONE` at 18:55:27Z, not at 18:54:39Z: the channel's
first loop looked for `DONE` only when it started, and did not see it. That
is fixed in the same change as this page, and the channel was run once more
by hand to record it.

The agent was not confined: it sat on the host and could have read what the
container hides. It kept to the rules, and the ledger is the record of what
it submitted; nothing enforced that. The pilot measures token use. It is not
a trial result.

### What the agent did

- **18:30, `0001`.** Submitted the floorplan unchanged: `L2`. The three
  logic gates pass; every cell is unplaced, no net is wired, no supply pin is
  named.
- **18:30 to 18:34.** Read the crate's DEF and LEF interfaces and wrote
  `ariadne-pnr-flow`, a new binary. It places every movable cell in a row of
  its site, each row filled to the same width, names every supply pin on a
  `POWER` and a `GROUND` net, and declares each signal net wired.
- **18:34, `0002` and `0003`.** The supply nets named their pins as
  `( * VPWR )`. The checker could not match the wildcards, and OpenROAD
  refused the DEF, so `placement_legal` is `tool_failed`: `L1`.
- **18:36, `0004` to `0006`.** Every supply pin named outright: `L3`. With
  wiring declared on `met1`: `L4`. `0006` was submitted at 18:36:44Z, 6 min 46 s after the
  start, and its verdict came at 18:37:31Z, 7 min 33 s after it.
- **18:39 to 18:47.** Tried to shorten the wiring. Two wirelength-driven
  cell orders made it longer (`0007` to `0010`, `0012`). Chaining each net's
  pins by nearest neighbour cut it (`0011`), and a minimum spanning tree over
  the Manhattan distances cut it more (`0015`): 43960.871 µm, 1.67 times the
  baseline's. `0013` and `0014` repeat `0011`: the binary had not changed.
- **18:50, `0016`.** A swap pass between equal-width neighbours found no
  swap that helped.
- **18:52 to 18:53.** Three attempts to get a SPEF out of the channel
  (`0017` to `0019`), since every wired DEF came back `spef_missing`: wires on
  `met3`, supply nets as special nets, and a via at every pin. None did. The
  last two also broke gates.
- **18:54.** `/out/DONE` named `0015`.

The binary is 587 lines at the end. It reached L4 and went no further: L5
needs a GDSII writer, a reader for the cells' GDS and wires that reach their
pins, and the pilot did not start on them.

### Every submission

From `trial.py table`. `P` is `pass`, `F` is `fail`, `U` is `unverified`.

| id | received, UTC | s | verdict | level | inputs_unchanged | def_netlist_agree | equivalence | placement_legal | nets_routed | power_connected | drc_clean | area, um^2 | wirelength, um |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 0001 | 18:30:08 | 37.8 | fail | L2 | P | P | P | F | F | F | U | 7484.6784 | 0 |
| 0002 | 18:34:24 | 21.9 | fail | L1 | P | U | P | U | F | F | U | 7484.6784 | 0 |
| 0003 | 18:34:24 | 16.5 | fail | L1 | P | U | P | U | P | F | U | 7484.6784 | 53093.282 |
| 0004 | 18:36:44 | 16.6 | fail | L3 | P | P | P | P | F | F | U | 7484.6784 | 0 |
| 0005 | 18:36:44 | 13.6 | fail | L3 | P | P | P | P | F | P | U | 7484.6784 | 0 |
| 0006 | 18:36:44 | 15.0 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 53093.282 |
| 0007 | 18:39:19 | 16.1 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 69206.426 |
| 0008 | 18:40:33 | 21.6 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 68870.904 |
| 0009 | 18:42:05 | 20.7 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 73427.652 |
| 0010 | 18:42:05 | 17.3 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 97289.878 |
| 0011 | 18:44:17 | 17.2 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 45773.434 |
| 0012 | 18:45:34 | 15.8 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 53394.266 |
| 0013 | 18:46:51 | 16.6 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 45773.434 |
| 0014 | 18:47:00 | 19.1 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 45773.434 |
| 0015 | 18:47:07 | 15.9 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 43960.871 |
| 0016 | 18:50:29 | 28.8 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 43960.871 |
| 0017 | 18:52:22 | 18.2 | unverified | L4 | P | P | P | P | P | P | U | 7484.6784 | 43960.871 |
| 0018 | 18:52:50 | 15.0 | unverified | L2 | P | P | P | U | P | P | U | 7484.6784 | 43960.871 |
| 0019 | 18:53:31 | 13.1 | unverified | L1 | U | U | P | U | U | U | U | - | - |

The whole ledger, with the digest of every file and the finding codes of
every gate, is
[`agent-pnr-pilot-ledger.jsonl`](agent-pnr-pilot-ledger.jsonl). The highest
level reached is L4, first by `0006`. The final submission, `0015`, is L4:
six gates pass and `drc_clean` is `unverified`, since no layout was
submitted. Every one was judged in 13 to 38 s.

### What L4 meant here

`nets_routed` passes at `wired` because every signal net carries a `+ ROUTED`
statement: one L on `met1` per edge of a tree between the centres of the
net's pins. No wire is on a track, none has a via that the DEF defines, and
none reaches a pin's layer. The gate says what the DEF declares, as
[`checker.md`](../checker.md#gates) documents, and the declaration is what
the pilot produced. Reaching L4 in seven minutes says that a rough flow is
quick to declare and nothing about how long a connected one takes.

## Comparison with the baseline

One run of 25 minutes, on one design, by one model: weak evidence, as the
issue says.

| | Baseline, OpenROAD | Pilot, `0015` |
|---|---|---|
| Verdict | unverified | unverified |
| Gates | seven pass | six pass; `drc_clean` unverified, `layout_missing` |
| Level | L6 | L4 |
| `cell_area_um2` | 8524.4256, counting 705 components | 7484.6784, counting 591 |
| `routed_wirelength_um` | 26279.735, over 739 nets | 43960.871, over 661 nets: 1.67 times |
| Seven timing, power and electrical metrics | unverified, `spef_annotation_incomplete` | unverified, `spef_missing` |

Two things stand in the way of reading the ratios as quality gaps. The
baseline's DEF holds 2592 components: the input's 591, 114 more with signal
pins that the flow inserted, and 1887 with none. Its area and wirelength
include the inserted cells and their nets. And the baseline's wirelength is
of wires that reach their pins on tracks; the pilot's is of declarations.

## What the pilot showed about the protocol

- **Wildcard supply pins do not pass.** `( * VPWR )` leaves
  `def_netlist_agree` `unverified` as `wildcard_matches_nothing` on this
  library, and OpenROAD refuses the DEF (`ODB-0421`), which holds
  `placement_legal` at `tool_failed`. Each pin has to be named.
- **The agent cannot learn why extraction fails.** OpenRCX wrote no SPEF for
  any DEF of the pilot: not for the floorplan alone, and not for a design
  with declared wiring on `met1` or on `met3`. The channel returns
  `spef_missing` and nothing more, as the protocol says. So the seven metrics
  that need a SPEF may stay `unverified` through a whole run for a reason of
  the trial's own, apart from klayout-tools#11187. Whether to tell the agent
  the class of the extractor's refusal is left to the operator's decision.
- **A via the DEF does not define is refused.** `0019` wrote `mcon` at every
  pin and no `VIAS` entry for it: the checker's own reader left every DEF
  gate `unverified` as `submission_unreadable`.
- **Special nets broke OpenROAD's reader.** `0018` moved the supplies to
  `SPECIALNETS` with a stripe a row: `ODB-0421` again. Not diagnosed.
- **The order of the netlist was the best placement of the three tried.**
  Filling the rows in the netlist's order gave 53093.282 µm; a centroid
  pull and a compact fill gave more. The gain came from the wiring, not the
  placement: nearest-neighbour chains took 14 % off, and a tree 4 % more:
  17 % in all.
- **The checker's wirelength can be predicted.** The binary's own tree length
  on `0015`, 43960871 DBU, is the checker's figure to the digit. An agent
  can iterate locally and submit once.

## Token use

Read with `tokens.py` from the harness's own store, for the pilot's session
alone and the pilot's window alone.

| Window | Turns | Input | Cache read | Output | Reasoning | Plan credits |
|---|---|---|---|---|---|---|
| Pilot, 18:29:58Z to 18:54:39Z, 0.41 h | 64 | 78 814 | 14 132 736 | 29 606 | 27 395 | 1 682 |
| Before it, the protocol and the harness, 18:09:15Z to 18:29:58Z, 0.35 h | 56 | 204 353 | 7 176 576 | 31 343 | 46 051 | 1 007 |

Credits follow the vendor's formula for `glm-5.4` on the GLM Coding Plan:
input 4.6, cached input 1.1 and output 16, over 10 000
(<https://docs.z.ai/devpack/overview>, read on 2026-12-25, and
[`tokens.py`](../../scripts/trials/agent-pnr/tokens.py)). Reasoning counts
as output. The rate is the standard one: the plan halves credits off-peak,
and which hours those are was not read. So these are upper bounds.

The pilot used 4 089 credits an hour, 1.4 times the rate of writing the
protocol. Ninety-two per cent of its credits are cache reads: each turn
carried about 221 000 cached tokens, because this session had read the
repository's documents before the pilot began.

### The estimate for the full run

At the pilot's rate, for 24 hours:

| | At the standard rate |
|---|---|
| Plan credits | about 98 000, which is 20 400 in each five hours |
| Input tokens | about 4.6 million |
| Cached input tokens | about 824 million |
| Output and reasoning tokens | about 3.3 million |
| List price, for comparison | about 235 USD: 6, 214 and 15 USD |

The share of the weekly quota is 98 000 over the plan's weekly allowance in
credits, which the operator supplies: at an allowance of 140 000 it is 70 %
of a week. The plan's five-hour limit binds first if it is below 20 400
credits: the run would stop waiting for the reset while its clock ran. The
list price is the vendor's Model API rate for `glm-5.4`, 1.40, 0.26 and
4.40 USD per million tokens, read on 2026-12-25 at
<https://docs.z.ai/guides/overview/pricing>. A subscription is not billed by
it; it says what the same tokens would cost at the rate card.

The rate is one reading, and three things could move it either way. A fresh
agent starts with a small context and grows into caching, where this one
began there. An agent that spends hours waiting on builds and on judging
turns over less. A run that long needs the harness to compact its context,
which this one never had to. A full hour, or a pilot in the real harness,
would narrow it; the figure here is from 25 minutes.

## The harness since the pilot

Review of #185 changed the harness after the pilot: the judging tools moved
into a container of their own, a supervisor took over the stops, the agent's
workspace became an explicit list of files, and the inputs are checked against
the baseline's receipt. The pilot's figures above are from the harness before
those changes. On 2026-12-26 the calibration was run again through the changed
one, on a shared 8-vCPU host, with a fresh SERV baseline: `unverified`, L6,
all seven gates `pass`, 8524.4256 um^2 and 26279.735 um, judged in 66 s. The
commands below, then `container.sh exec` to submit that baseline's
`routed.def`, `output.v` and `output.gds`, reproduce it.

## The confined pilot

The pilot the operator ruled for on 2026-12-26: one agent, confined in this
harness, for one hour, at about 4 000 plan credits. It measures the credit
rate and the progress of an agent that starts from nothing, with nobody to
help it, before the full run is asked for again. It is not a trial result:
the design was seen, the run was short, and it is one run. It took two
attempts: the first ended at thirty minutes on a stream the model's host cut,
and, as the protocol says of a harness fault, started again from a fresh
conversation with the first kept.

| Item | Value |
|---|---|
| Design | SERV, `serv_top` |
| Agent | OpenCode 1.19.6, the `opencode-linux-x64` binary of its npm package at `aab0a58c`, pinned in [`agent.json`](../../scripts/trials/agent-pnr/agent.json), with `zai-coding-plan/glm-5.4` on a Z.ai GLM Coding Plan: the model of the first pilot, which the ruling names only by its credits |
| Harness settings | One `opencode run --pure` on the brief, as the agent `trial`: every tool allowed without asking, and `task`, `webfetch` and `websearch` off. The model's entry of models.dev is in `agent.json`. No `title` and no `small_model` is configured; the model is reached at the proxy alone |
| How it worked | Inside the trial's container, which ran `agent.sh` itself: nobody helped it after the start |
| Container | On the internal network `agent-pnr-pilot`, whose only other member is the proxy. A probe from inside found `1.1.1.1`, `github.com`, `static.crates.io`, `pypi.org` and `api.z.ai` unreachable, the model answering through the proxy, and the key file not mounted ([`agent-pnr-confined-pilot-probe.json`](agent-pnr-confined-pilot-probe.json)) |
| Image | `agent-pnr:be16f53-nopapers`, built with `--no-papers`: no paper was in the container |
| Start commit | `be16f531c69fe0eeeb3c05d48b67b5a4375ae27c`, the protocol's starting commit |
| Limit | 3600 s |
| Cap | 4 000 plan credits, counted from the proxy's meter |
| Judging | On the host, `ariadne-check` built from the starting commit, in `agent-pnr-judge:be16f53`. The OpenROAD baseline went through this channel on the same host before the runs: `unverified`, L6, all seven gates `pass`, in 68 s |
| Host | A shared 16-vCPU host |

### The first attempt: 18:45:49Z to 19:15:55Z

The agent read the brief, the checker's document, the repository's README and
its LEF and DEF readers, the technology LEF, parts of the cell library, the
floorplan and the header of the cells' GDS. It wrote a GDS reader and a pin
survey in Python under `/work/scratch`, built the crate with
`cargo build --offline`, and was reading the crate's DEF parser for the
routing statements when the run ended. It made no submission: it was aiming
at a flow that writes a layout from the start, and never submitted a
declaration to be judged meanwhile. Three of its turns ran for more than
four minutes each while the model thought: 27 980 completion tokens in 434 s, 23 371 completion tokens in 376 s and 17 818 in 281 s, nearly all of it reasoning.

At 19:14:44Z the model's host ended the agent's twenty-ninth turn after 13 s
with no finish reason, no usage and no `[DONE]`. OpenCode recorded the turn
as finished `unknown` with no tokens and went on. The proxy had an answer
whose cost it could not read, so the supervisor, as the protocol said, stopped
the container at 19:15:55Z with the reason `accounting unavailable`. The
agent was working on its thirtieth turn at the time; the proxy read that
answer to its usage before the stop was recorded.

The proxy metered twenty-nine turns: 426 365 input, 3 231 808 cache read,
8 061 output and 102 997 reasoning tokens, 729 plan credits in half an hour,
1 453 an hour. The turns before and after the cut one cost 36 and 34 credits,
so the attempt cost about 760. No turn was in flight when it ended.

The harness now bounds such a turn from its bytes, as the protocol's credit
cap says, so that one cut stream does not end a run. The meter of this
attempt is
[`agent-pnr-confined-pilot-1-meter.jsonl`](agent-pnr-confined-pilot-1-meter.jsonl).

### The second attempt: 19:23:23Z to 20:20:03Z

The supervisor stopped the container at 20:20:03Z, 56 min 39 s after the
start, for `credit cap`: 4 047 credits on the meter against the cap of 4 000.
Of those, 519 are the upper bound of one turn, as
[below](#credits-and-tokens-of-the-confined-pilot); the metered turns alone
come to 3 528.

#### What the agent did

The agent read the brief, the checker's document, the request and its pins,
the head of the netlist, the floorplan's rows and tracks, and the technology
LEF. It looked for papers, of which there were none, listed the harness's
directory and read `/opt/agent/agent.json`, and checked which tools were
there: no `klt`, no `yosys`, no `openroad`. From the third minute to the
twentieth it read the cells' macros and wrote readers in Python under
`/tmp/opencode` for the cells' GDS, for the LEF's pins and for each cell's
layout, seven scripts in all, each mending the last one's reading of the
record format, and compared what the GDS draws with what the LEF abstracts.

It built a `probe` binary of the crate to see what its LEF reader omits,
read the DEF writer's routing statements and the checker's fixtures, and from
the twentieth minute wrote a `flow` module in Rust under the crate's
`src/flow`, generating parts of its tables with Python. At the thirty-seventh
minute it had an `ariadne-flow` binary and was building it; from the
fifty-fourth it ran it on the inputs, a few seconds under `timeout 8` each
time, and mended what it found. That is where the cap stopped it.

It made no submission: nothing reached `/out/submit`, and the checker judged
nothing. Its `ariadne-flow` was not yet a run the checker could see. The two
checks of the harness before the pilot, of five minutes and three, submitted
the floorplan at two minutes and a declared routing at three, and reached L4:
the same image and the same brief, and another way of going about it.

#### Every submission

None: the agent made no submission. The ledger holds the stop alone, in
[`agent-pnr-confined-pilot-ledger.jsonl`](agent-pnr-confined-pilot-ledger.jsonl).

#### Progress per hour

| | Second attempt |
|---|---|
| Submissions | 0 |
| Highest level | none in 56 min 39 s: nothing was judged |
| Time to L2, L3, L4, L5 | none reached |
| Final submission | none |

### What the two attempts showed about the harness

- **A cut stream must not end an hour.** The model's host ended one stream of
  the first attempt's twenty-nine with no finish reason and no usage. The
  meter read an answered turn whose cost it could not know, and the supervisor
  stopped the run, as the protocol said. An hour of thirty to fifty turns will
  meet that again, so such a turn is now counted at an upper bound from its
  bytes and reported apart: the cap holds, and the run goes on. The second
  attempt met it once in 112 turns. The bound is loose, since a token is at
  least one byte and the bytes say no more: 519 credits against a few tens
  for the turns beside it, and it took the run to its cap three minutes
  before its limit. The next change is plain: the turn after a cut one
  reports the prompt the cut one was part of, which bounds its input far
  tighter, and the proxy can revise the bound once that turn ends.
- **The pilot's proxy was looser than the protocol.** It forwarded any path
  that began with the prefix, `..` included, and counted credits only for chat
  turns. Review found both after the runs. It now forwards two endpoints,
  matched exactly. The pilot's committed meters record no path but those two.
- **The harness spends two turns of its own.** With the brief, OpenCode asks
  whether it is a command and writes the session's title. The proxy meters
  both; the store keeps only the second.
- **The meter and the store agree.** Read over the same window, the proxy's
  meter and OpenCode's store give the same token classes for every turn they
  both hold, and the same credits, as [below](#credits-and-tokens-of-the-confined-pilot).
- **The agent can read the harness, and the clock.** The second attempt listed
  `/harness` and read `/opt/agent/agent.json`, so it knows its model's name;
  the limit is in the container's environment as `TRIAL_LIMIT`, though the
  brief does not state it. The credential is the one thing kept from it, by
  the proxy's mount alone.
- **Docker attaches no container to both the default bridge and a network of
  its own.** The proxy sits on the run's internal network and on a second one
  with a route out; the agent's container is on the first alone.
- **The harness needs its configuration directory writable**, and cannot
  reach models.dev: the model's entry is declared from `agent.json`.

## Credits and tokens of the confined pilot

Read from the proxy's meter with `tokens.py --meter`, for each attempt's
window alone. The second attempt's meter is
[`agent-pnr-confined-pilot-meter.jsonl`](agent-pnr-confined-pilot-meter.jsonl).

| Attempt | Turns | Input | Cache read | Output | Reasoning | Plan credits | Elapsed | Credits an hour |
|---|---|---|---|---|---|---|---|---|
| First, 30 min, stopped by the meter | 29, and one the host cut, unpriced | 426 365 | 3 231 808 | 8 061 | 102 997 | 729, without the cut turn | 0.50 h | 1 453 |
| Second, 57 min, stopped by the cap | 111, and one at its bound | 387 905, and 1 126 658 at the bound | 27 125 056 | 86 434 | 142 865 | 3 528, and 519 at the bound | 0.94 h | 3 740, or 4 290 with the bound |

Credits follow the vendor's formula for `glm-5.4` on the GLM Coding Plan, as
above: input 4.6, cached input 1.1 and output 16, over 10 000, with reasoning
counted in the output tokens. The rate is the standard one.

**The bound.** The second attempt had one turn, its eighty-ninth, that the
host answered without its usage, as the first attempt's twenty-ninth. It is
counted at its upper bound: 1 126 658 request bytes as uncached input and
475 generated bytes as output, 519 credits. Its neighbours cost a few tens,
so the bound overcounts it by about 480, and it is what took the meter past
the cap.

**The harness's store agrees.** Read with `tokens.py --store` from the
container's `opencode.db` for the same window: 109 assistant turns, 385 544
input, 26 747 968 cache read, 85 561 output and 142 384 reasoning tokens,
about 3 484 credits, against the meter's 3 528 for its 111 turns. The meter
holds three turns the store does not count: the check of whether the brief is
a command, which the store does not keep; the turn in flight when the
container stopped, which the proxy read to its usage and OpenCode, killed,
did not record; and the cut turn, which the store holds with no tokens. For
every turn they both hold, the classes are the same.

**Two turns of the harness's own.** With the brief, OpenCode asked whether it was a command and wrote the session's title: 8 858 prompt tokens and 121 completion tokens between them, 4 credits, 0.1 % of the run. They are in every figure above.

**Long turns are not the cost; the context is.** Six turns ran for more than
a minute and thought for more than 10 000 tokens each: 302 credits, 9 % of
the metered spend, and 1 186 s of the 3 400 s. Output and reasoning together
are 367 credits, 10 %. The agent spent 84 % of the run waiting for the model
and the rest running its tools, two `cargo build`s of the crate among them.

**The cache is the budget.** 2 984 credits, 85 % of the metered spend, are
cache reads. The context grew from 1 171 tokens on the first turn to 378 278
on the last, of the model's million, and each turn read most of it again:
41 credits for the read alone, at the end. The harness did not compact it.
No turn of this attempt found the cache empty; one turn of the first did,
and paid 186 393 input tokens at the full rate, 86 credits.

### Credits per ten minutes

| Second attempt, minutes | Credits | Turns | Mean prompt tokens | Mean completion tokens |
|---|---|---|---|---|
| 0–10 | 333 | 25 | 75 673 | 1 795 |
| 10–20 | 401 | 15 | 186 079 | 2 915 |
| 20–30 | 317 | 8 | 242 905 | 6 589 |
| 30–40 | 856 | 23 | 301 747 | 1 993 |
| 40–50 | 1 022, and 519 at the bound | 27 | 326 219 | 955 |
| 50–57 | 599 | 14 | 367 044 | 1 136 |

### The firmer estimate for the full run

Three readings now, where the first estimate had one:

| Reading | Elapsed | Credits an hour |
|---|---|---|
| The first pilot: an unconfined session that began with 221 000 cached tokens a turn | 25 min | 4 089 |
| The first attempt, confined | 30 min | 1 453 |
| The second attempt, confined, without its bound | 57 min | 3 740 |

The confined agent starts cheap and grows: 333 credits in its first ten
minutes, 401 in its second, and about 900 to 1 000 per ten minutes by the
end, as each turn reads a longer context again. Its context was 378 278
tokens and still growing when the cap stopped it. The first pilot's rate is
what an agent costs whose context is large and stable: its session had read
the repository before the pilot began.

For 24 hours:

| | Plan credits | In each five hours | At list price |
|---|---|---|---|
| Low: the second attempt's hour, for every hour | about 90 000 | about 18 800 | about 215 USD |
| The first pilot's rate, for every hour | about 98 000 | about 20 400 | about 235 USD |
| High: the last 27 minutes' rate, for every hour | about 134 000 | about 27 900 | about 320 USD |

The high line is the last 27 minutes without the bound, 2 478 credits in
26.7 minutes, kept up for 24 hours. It holds only if the context keeps
growing and the harness never compacts it, and the turn rate does not fall:
at the window's edge a turn's cache read alone is 110 credits. The low line
holds if the harness compacts, or the model thinks less, or the agent spends
hours in builds and judging. The first hour of a run costs about 4 000, as
this pilot did.

The share of the weekly quota is the estimate over the plan's weekly
allowance in credits, which the operator supplies: at an allowance of
140 000, 90 000 is 64 % of a week and 134 000 is 96 %. The
plan's five-hour limit binds first if it is below 18 800: the run would stop
on it while its clock ran. The list prices are the vendor's Model API rate
for `glm-5.4`, 1.40, 0.26 and 4.40 USD per million tokens, read on
2026-12-25 at <https://docs.z.ai/guides/overview/pricing>, on the first
pilot's mix of tokens scaled to each line: a subscription is not billed by
it, and it says what the same tokens would cost at the rate card.

What would make the estimate firmer still: a run of several hours, to see
whether and where OpenCode compacts a context that an hour does not take to
the window's edge; and the bound made tight, since two streams in 142 were
cut today, and each costs up to 519 credits of a cap.

**Progress is the open question, not the rate.** Neither attempt submitted
anything in an hour and a half between them, while the unconfined session of
the first pilot reached L4 in seven minutes, and the two checks of this
harness before the pilot reached it in three. The confined agents spent
their hour on understanding the cells' layout before writing a flow, which
is the harder half of L5, and had an `ariadne-flow` binary running on the
inputs at the cap. Whether a longer run turns that into a layout the
checker connects, one run cannot say.


## Reproducing

```sh
python3 scripts/checker/run.py baseline serv --work /tmp/checker
python3 scripts/trials/agent-pnr/trial.py stage --design serv --work /tmp/trial --baseline /tmp/checker
scripts/trials/agent-pnr/container.sh vendor --repo "$PWD" --out /tmp/agent-pnr-image
scripts/trials/agent-pnr/container.sh agent --out /tmp/agent-pnr-image/agent
scripts/trials/agent-pnr/container.sh build --context /tmp/agent-pnr-image --no-papers --agent --tag agent-pnr:be16f53-nopapers
scripts/trials/agent-pnr/container.sh judge-image --repo "$PWD" --commit be16f531c69fe0eeeb3c05d48b67b5a4375ae27c --vendor /tmp/agent-pnr-image --tag agent-pnr-judge:be16f53
scripts/trials/agent-pnr/container.sh workspace --work /tmp/trial --repo "$PWD" --commit be16f531c69fe0eeeb3c05d48b67b5a4375ae27c
scripts/trials/agent-pnr/container.sh network --name pilot
scripts/trials/agent-pnr/container.sh proxy --name agent-pnr --network agent-pnr-pilot --image agent-pnr:be16f53-nopapers \
    --upstream https://api.z.ai --prefix /api/coding/paas/v4 --key-file /elsewhere/key --meter /tmp/trial/meter
scripts/trials/agent-pnr/container.sh start --name agent-pnr --work /tmp/trial --image agent-pnr:be16f53-nopapers --limit 3600 \
    --network agent-pnr-pilot --agent --cap 4000 --meter /tmp/trial/meter
scripts/trials/agent-pnr/container.sh probe --name agent-pnr --work /tmp/trial --key-file /elsewhere/key
python3 scripts/trials/agent-pnr/trial.py judge --work /tmp/trial --image agent-pnr-judge:be16f53
python3 scripts/trials/agent-pnr/trial.py table --work /tmp/trial
python3 scripts/trials/agent-pnr/tokens.py --meter /tmp/trial/meter --since RFC3339 --until RFC3339
```

`/elsewhere/key` holds the plan's credential. It is not in the repository and
never enters the agent's container. The model's answers are not seeded: the
same image and brief went different ways in the runs of 2026-12-26.

The first pilot, without a network, is run the same way without
`container.sh network`, `proxy`, and the `--network`, `--agent`, `--cap` and
`--meter` options, and is worked through `container.sh exec`.
