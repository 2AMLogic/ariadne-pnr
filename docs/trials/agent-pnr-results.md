# Agent place-and-route trial: results

The record of #79, beside its [protocol](agent-pnr-protocol.md). The full
run has not been made and is not approved. This page holds
the pilot of 2026-12-25 and what it showed.

## Status

| Step | State |
|---|---|
| Protocol committed | Yes, at `036a61d` on `feature/issue-79`, before the pilot |
| Pilot run, token estimate posted | Yes, 2026-12-25; [below](#token-use) |
| Operator's decision | 2026-12-26, on #79: after #185 merges, a one-hour pilot in the real harness, about 4 000 credits, reporting the credit rate and progress per hour. The 24-hour run is not approved; it is asked for again with that estimate |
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

## Reproducing

```sh
python3 scripts/checker/run.py baseline serv --work /tmp/checker
python3 scripts/trials/agent-pnr/trial.py stage --design serv --work /tmp/trial --baseline /tmp/checker
scripts/trials/agent-pnr/container.sh vendor --repo "$PWD" --out /tmp/agent-pnr-image
scripts/trials/agent-pnr/container.sh build --context /tmp/agent-pnr-image --no-papers --tag agent-pnr:be16f53-nopapers
scripts/trials/agent-pnr/container.sh judge-image --repo "$PWD" --commit be16f531c69fe0eeeb3c05d48b67b5a4375ae27c --vendor /tmp/agent-pnr-image --tag agent-pnr-judge:be16f53
scripts/trials/agent-pnr/container.sh workspace --work /tmp/trial --repo "$PWD" --commit be16f531c69fe0eeeb3c05d48b67b5a4375ae27c
scripts/trials/agent-pnr/container.sh start --name agent-pnr --work /tmp/trial --image agent-pnr:be16f53-nopapers --limit 3600
scripts/trials/agent-pnr/container.sh probe --name agent-pnr --work /tmp/trial
python3 scripts/trials/agent-pnr/trial.py judge --work /tmp/trial --image agent-pnr-judge:be16f53
python3 scripts/trials/agent-pnr/trial.py table --work /tmp/trial
python3 scripts/trials/agent-pnr/tokens.py --store OPENCODE_DATA --session SESSION --since RFC3339 --until RFC3339
```
