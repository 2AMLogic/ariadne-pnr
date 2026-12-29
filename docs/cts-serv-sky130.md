# SERV clock tree on SKY130, timed by OpenSTA

On 2026-12-29, `ariadne-cts` and OpenROAD's clock tree synthesis each
buffered the clock of the engine's [SERV placement](placement-serv-sky130.md),
and OpenSTA timed both results from their placements. This is a pre-route
measurement: no clock wire is routed, and neither tree's figures are silicon
or post-route figures.

## Result

**Both trees are legal and reach all 163 flip-flops.** The engine inserts one
`clkbuf_8`; its tree has 13.2 ps of skew and 655 ps of latency under the
external timer, with clock slew up to 789 ps. OpenROAD's two-level tree of 17
`clkbuf_16` has 11.1 ps of skew, 441 ps of latency and at most 74 ps of slew.
No skew or slew target was set.

The table's engine tree depends on loose load limits. With limits that keep
each buffer's output transition near the value its delay model assumes, the
engine builds a different tree, of 11 `clkbuf_16` in three levels, measured
under [Load limits](#load-limits).

| Rising edge from port `clk` to the flip-flop `CLK` pins, ps | Engine tree | OpenROAD tree |
|---|---|---|
| Smallest arrival | 641.533 | 429.964 |
| Largest arrival | 654.765 | 441.018 |
| Skew, largest minus smallest | 13.232 | 11.054 |
| Largest rise transition at a `CLK` pin | 789.006 | 74.279 |
| Sinks timed of 163 | 163 | 163 |
| Missing or unclocked sinks | 0 | 0 |

| The written DEF | Engine | OpenROAD |
|---|---|---|
| `check_placement -verbose` | passed | passed |
| Added clock buffers | 1 `clkbuf_8` | 17 `clkbuf_16` |
| Added loads that drive nothing | 0 | 15 |
| Buffers from the source to each sink | 1 | 2 |
| Clock nets | 2 | 18 |
| Original instances moved or reoriented, of 591 | 3 | 198 |
| Connectivity comparison | passed | 163 sinks reached once; fails on the 15 added loads alone |

OpenROAD's figures include its `detailed_placement`, run after
`clock_tree_synthesis` to legalize the inserted cells. Its 15 added loads are
the dummy loads its log reports: `bufinv_16` (2), `inv_6` (4), `inv_8` (4),
`clkinv_2`, `clkinv_4`, `clkinv_8` (2) and `clkbuf_4` (1), each with its
input on a leaf clock net and its output unconnected. The comparison counts 43
departures for them. It finds no other change in either design.

### The engine's Elmore figures beside the external timer

| Engine tree, ps | Smallest arrival | Largest arrival | Skew | Wire, um | of which detour, um |
|---|---|---|---|---|---|
| Elmore, designed | 975.275 | 975.275 | 0.000 | 2001.5 | 6.4 |
| Elmore, legalized | 976.859 | 977.259 | 0.399 | 2009.5 | 16.7 |
| Elmore, rebalanced | 977.862 | 977.862 | 0.000 | 2012.0 | 19.6 |
| OpenSTA on the written DEF | 641.533 | 654.765 | 13.232 | not reported | none |

Per sink, OpenSTA minus the rebalanced Elmore arrival lies between -336.3 and
-323.1 ps. The two measure different interconnect:

- **Wire length.** The engine's zero-skew tree has 2012.0 um of wire. The
  timer does not see that tree: the DEF holds pins and nets, and
  `estimate_parasitics -placement` builds its own tree over them. It reports
  175.3 fF of wire on the buffered net, which at 0.214962 fF/um is 815 um.
  The engine models 722.9 fF on the buffer output; the timer reports 449.0 to
  475.9 fF.
- **Detour.** The written DEF has no routed detours. Here they are 19.6 um of
  the 2012.0 um, so their absence is a small part of the difference.
- **Skew.** The engine balances its own tree to zero. The timer's estimated
  tree is not that tree, and nothing balances it.
- **Buffer delay.** The engine takes the delay as linear in the load at one
  input transition. The timer interpolates the Liberty tables at the
  propagated transition and computes wire delay with its own reduction.
- **Source.** Both take the clock port as an ideal driver.

The engine's figures are therefore not a prediction of this timer's result.
Routing the engine's tree as designed would be needed to compare the two on
the same wire.

### Load limits

Without `max_transition_ps`, `ariadne-cts` has one load limit per cell and no
transition model. The measured run
uses the Liberty `max_capacitance` of each cell: 517.3, 909.1 and 1531.7 fF
for `clkbuf_4`, `_8` and `_16`. Those allow the single `clkbuf_8` to drive all
163 sinks, far past the loads at which the model's assumed transition holds.

The script also runs the request with each limit set to the load whose output
transition equals the assumed 122.5 ps: 36.9, 64.1 and 104.7 fF, and checks
and times the tree the engine builds from it. Until
[#282](https://github.com/2AMLogic/ariadne-pnr/issues/282) the engine refused
this request. It now plans it level by level: see the `cts::buffer` module
documentation.

| Transition-matched limits | Engine tree |
|---|---|
| Added clock buffers | 11 `clkbuf_16` |
| Buffers from the source to each of the 163 sinks | 3 |
| Largest buffer stage load, of its limit, fF | 100.7 of 104.7 |
| `check_placement -verbose` and connectivity comparison | passed |
| Original instances moved or reoriented, of 591 | 244 |
| Elmore latency, rebalanced, ps | 571.2 |
| Elmore skew: designed, legalized, rebalanced, ps | 0.000, 6.590, 0.000 |
| Wire, rebalanced, um, of which detour | 2750.1, 656.2 |
| OpenSTA smallest and largest arrival, ps | 438.002, 451.450 |
| OpenSTA skew, ps | 13.448 |
| OpenSTA largest rise transition at a `CLK` pin, ps | 86.856 |

The detour is mostly the load wire that gives the buffers of a level one
delay. It is in the engine's model only: the DEF holds no shape for it, so
OpenSTA's estimated tree does not include it, and the skew and latency it
reports are not those of the tree the engine balanced. The moved instances are
the legalizer's answer to eleven buffers on this placement; the effect on
signal timing and wirelength is not measured here.

### Transition limit

On 2026-12-29, `ariadne-cts` at commit `04b0b6c`, with the transition limit of
[#328](https://github.com/2AMLogic/ariadne-pnr/issues/328), ran the same placed
DEF twice: with the Liberty-limit request above (cap-only), and with that
request plus `max_transition_ps` 150 and the transition models described under
[Method](#the-slew-bounded-request) (slew-bounded). OpenSTA timed both as
above.

| | Cap-only | Slew-bounded |
|---|---|---|
| Added clock buffers | 1 `clkbuf_8` | 21 |
| Original instances moved or reoriented, of 591 | 3 | 366 |
| `check_placement -verbose` and connectivity comparison | passed | passed |
| OpenSTA largest rise transition at a `CLK` pin, ps, 20–80 % (library thresholds) | 789.006 | 65.038 |
| The same, converted to 10–90 %, ps | 1052.0 | 86.7 |
| Engine's largest modeled transition, rebalanced, ps, 10–90 % | not judged | 139.3 |
| OpenSTA skew, ps | 13.232 | 20.017 |
| OpenSTA smallest and largest arrival, ps | 641.533, 654.765 | 435.277, 455.294 |

The limit holds for the engine's modeled rebalanced tree, not for the external
timer's result. Here the timer's transition is lower than the model's: its
estimated wire does not include the tree's detour (1312.9 of 3522.2 um), and
it computes wire transition differently. Another placement or library may
differ in either direction. External skew is recorded beside it and is not
bounded: it rose by 6.8 ps. The effect of moving 366 instances on signal timing
and wirelength was not measured.

## Method

### Input

The starting DEF of both runs is the engine's placement of
[placement-serv-sky130.md](placement-serv-sky130.md), SHA-256
`c75d99f7089994750573a5a759291836f062791ddb5bab35525a46056e779044`: 591
components, 1000 DBU per um. Its clock net `clk` runs from the top-level pin
`clk` to 163 `CLK` pins, one for each of the 163 flip-flops (`dfxtp_1` and
`edfxtp_1`). No flip-flop is off the net and the net has no other load.

### The CTS request

[`cts.py`](../scripts/checker/cts.py) writes `request.json` from the pinned
files.

**Cells.** `sky130_fd_sc_hd__clkbuf_4`, `_8` and `_16`, pins `A` and `X`; the
script checks the Liberty function is `(A)`.

**Operating point.** TT, 25 C, 1.80 V; the rising edge; an input transition of
122.474 ps, a point of the Liberty tables' input axis.

**Linear model.** `cell_rise` and `rise_transition` are interpolated to that
input transition. The delay is a least-squares line through `cell_rise` at the
table loads below the load limit and at the limit: the intercept is
`intrinsic_delay_fs` and the slope `drive_resistance_ohm` (1 ns/pF is
1 kohm). Capacitances are `rise_capacitance` in fF (1 pF is 1000 fF).

| Cell | input cap, fF | drive, ohm | intrinsic, fs | max load, fF | largest fit error, ps |
|---|---|---|---|---|---|
| `clkbuf_4` | 2.228 | 2016.93 | 139,609 | 517.283 | 7.2 |
| `clkbuf_8` | 4.157 | 1160.04 | 134,723 | 909.128 | 6.6 |
| `clkbuf_16` | 7.894 | 688.71 | 139,317 | 1531.687 | 7.4 |

The transition-matched request fits each line up to its own smaller limit, so
its resistances and delays differ; #282 lists them.

**Sinks.** `dfxtp_1/CLK` 1.877 fF and `edfxtp_1/CLK` 1.841 fF.

**Wire.** `met3` of `flow/platforms/sky130hd/setRC.tcl` in the pinned OpenROAD
image, the layer that script assigns to clock wire: 1.66281e-4 kohm/um and
2.14962e-4 pF/um, which are 1.66281e-4 ohm/DBU and 2.14962e-4 fF/DBU. The
script reads the two values from the image.

### The slew-bounded request

`request-slew.json` is `request.json` with three additions. Each cell's pair is
a least-squares line through `rise_transition` at the same input transition and
the loads up to `max_capacitance`, converted from the library's 20–80 %
thresholds to 10–90 % by the factor 80/60, a linear-edge approximation. The
source driver's pair is zero, as the timer drives the clock port ideally. The
limit is `max_transition_ps` 150.

| Cell | intrinsic, ps | slope, ps/fF | largest fit error, ps |
|---|---|---|---|
| `clkbuf_4` | 25.12 | 3.826 | 5.0 |
| `clkbuf_8` | 26.66 | 2.183 | 4.2 |
| `clkbuf_16` | 30.59 | 1.290 | 4.6 |

The run used the OpenROAD image, PDK files and placed DEF listed below, with
`rustc` 1.100.0 and a release build of the change that added the limit.
`request-slew.json` has SHA-256
`bd10c7562da71d0c27836b6180a72149ae6be71f8fd5d2eab7404dbb1332e637`,
`engine-slew.def`
`cd972312353d436efd7a09abc40660c75b231098cf98a2e09aaba75033e18eb7` and
`engine-slew-report.json`
`8e56a321052c13ade87b95fc12f8f972d083cecc364abb6090f8a419789386b7`. The
cap-only and transition-matched outputs of this run have the hashes listed
below.

### OpenROAD's tree

[`cts-openroad.tcl`](../scripts/checker/cts-openroad.tcl): `create_clock` with
period 20 ns, the same `setRC.tcl`, `clock_tree_synthesis -buf_list` of the
same three cells with `-root_buf sky130_fd_sc_hd__clkbuf_16`, then
`detailed_placement`. Everything else is its default, among them dummy loads,
`clkbuf_16` as the sink buffer and an H-tree. Its settings therefore differ
from the engine's in more than the algorithm: no load limit or wire value from
the request reaches it.

### Timing and checks

Both DEF files are read by
[`time-clock.tcl`](../scripts/checker/time-clock.tcl): the pinned LEF pair and
Liberty, `create_clock` on `clk` with period 20 ns,
`set_propagated_clock`, `setRC.tcl` and `estimate_parasitics -placement`. Each
register clock pin's `arrival_min_rise` and `arrival_max_rise` must be finite
and equal. The expected pins are those of the clock net before CTS.

[`check-placement.tcl`](../scripts/checker/check-placement.tcl) exits zero on
a violation, so the script reads its verdict line. The connectivity
comparison, `compare` in `cts.py`, walks from the port through the listed
buffers and requires every original instance with its master, every other net
with its endpoints, every original sink exactly once, and no other load,
driver, cycle or unreached net.

## Versions and hardware

| | |
|---|---|
| Host | Intel Xeon Platinum 8488C, 16 logical CPUs (8 cores, 2 threads each), 61 GiB, Linux 7.0.0-1021-aws, shared |
| Engine | `ariadne-cts` release build of `d1fc16b106b2fff5c737a167a4d46c7136ed9ebd` |
| `rustc` | 1.101.0 (`4fe83d837`) |
| OpenROAD and OpenSTA | `26Q3-1510-g6cb3f2b704`, image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`, run with Docker |
| `klt`, Yosys | `0.10.15.dev766+gf8010b904faa`, `0.67+post` (placement input, same SHA-256 as below) |
| PDK | `open_pdks` `f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`, `sky130A` |

| Input | SHA-256 |
|---|---|
| `sky130_fd_sc_hd__nom.tlef` | `5de46c6f7c2cf82599b93d30a6459465f770f63c85b36182c672782219938519` |
| `sky130_fd_sc_hd.lef` | `3a3ea4e9d0973402702764d897659e52fe3d413eb48c306cd811de40a75264fa` |
| `sky130_fd_sc_hd__tt_025C_1v80.lib` | `8e78e14442062dba34d414fca6490b2f6b96038d4510d1438ca44fee31487135` |
| Placed DEF | `c75d99f7089994750573a5a759291836f062791ddb5bab35525a46056e779044` |

| Output | SHA-256 |
|---|---|
| `request.json` | `9d8e0458dc61fd187182ffc2f95f0c7fdb474e50c448248573eef247f112afa5` |
| `engine.def` | `2f33e15ed27f99b129d689b6b067370b5808abe0cb5d32d4dd1ade52c9edaae1` |
| `engine-report.json` | `f2a9babcb3569a91dd3f1ed7826784a9108df951b4b2fcc9925b9c55d83f59fd` |
| `openroad.def` | `1bff714e715aef52254240822a79ac8241157a6e31260a8f0cafc42a41d5c18d` |
| `request-matched.json` | `75d7e6fc3c67e28a400754fc9aea1199b83bfb6405731393f1c34d811ad87bee` |
| `engine-matched.def` | `0e0112cd453bcc19fc55a75666e9d928d4e2ba2bbf59ed0e5118e2fc134140e9` |
| `engine-matched-report.json` | `187a56ea3859d92f19800ff1538cebdc60f313a11c944827dbfb173f457c214c` |

The Liberty-limit request, DEF files and engine report have the same hashes as
in the run of 2026-12-28, before the level-by-level plan. The script also
runs the engine twice within an attempt and stops if the outputs differ.

## Reproducing

Needs what the [checker](checker-baselines.md#reproducing) needs. From the
repository root:

```
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release -p ariadne-pnr --bin ariadne-metrics --bin ariadne-place --bin ariadne-cts
python3 scripts/checker/run.py place serv --work /tmp/placement \
  --placer target/release/ariadne-place \
  --metrics target/release/ariadne-metrics
python3 scripts/checker/run.py cts serv --work /tmp/placement \
  --cts target/release/ariadne-cts
python3 -m unittest discover -s scripts/checker
```

Each attempt writes `<work>/serv/cts-runs/attempt-*/cts/`: the requests, the
input and output DEF files, the engine report, `arrivals-engine.json`,
`arrivals-openroad.json`, `per-pin.json` (each sink's three Elmore arrivals
beside both external ones), `cts.json` and `logs/`. The transition-matched
tree adds `engine-matched.def`, its report and `arrivals-engine-matched.json`.
If the transition-matched request fails, the command exits with the
diagnostic in the attempt's `cts.json` and `engine-matched.err`. The
slew-bounded tree adds `request-slew.json`, `engine-slew.def`, its report and
`arrivals-engine-slew.json`. A CTS refusal is recorded in `engine-slew.err`.
`run.py cts` needs Docker, the pinned OpenROAD image and the saved placed DEF,
LEFs and Liberty from the selected `placement.json`. It prints `SKIPPED` if
any of these are missing and fails if a saved input's digest has changed.
`<work>/serv/cts.json` is replaced only after the checks pass, including a
rebalanced transition within the configured limit for the modeled tree. The
OpenSTA measurements are reported separately. The engine report lists all
163 sinks, none omitted. No PDK file is committed.

## Limitations

- One design, one placement, one corner, rising edge, setup-style arrivals.
- No routing, extracted parasitics, crosstalk, tap cells or power grid.
- The wire is estimated by one tool, which is also the reference tree's
  builder.
- The transition models are lines at one input transition, and only the one
  limit of 150 ps was measured.
- The engine's linear model ignores input transition, and its tree at the
  loads used runs far from the transition it was fitted at.
- The Liberty reading in `cts.py` covers only the attributes and tables named
  here.
