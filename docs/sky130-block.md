# A small SKY130 block through the engine

The first exercise of the placement and routing code on a real PDK
(#252). A 50-cell counter is synthesized and floorplanned on
`sky130_fd_sc_hd` by the checker's own steps, placed and routed by this
engine, and judged by `ariadne-check` if it routes. **The engine places
the block and stops at routing with a typed error**, recorded below with its
cause as far as it is known. Engine defects found on the way are fixed,
each with a regression test; the stop that remains is that the detailed route
does not converge.

Recorded on 2026-12-28 with the experiment at `01551cf` (base `23e127d`), on an 8-vCPU AWS dispatch
worker shared with other work, so the times below are not a performance
claim about any tool. The router's stops were measured again for #255 (stops
2 and 3 below) and for #267 (stops 3 to 5); the block was run again on
2026-12-29 for #277 (stop 4) and for #287 (the routing row and stops 5 and
6); the other rows are from the first run.

## Result

| Stage | Outcome |
|---|---|
| `klt synthesize` | 50 cells of 23 types on `sky130_fd_sc_hd`: 8 `dfxtp_1`, 42 combinational; 407.8912 um², of which 160.1536 um² sequential |
| `klt place-and-route` to `floorplan` | a 41.935 um square die, 11 rows of `unithd` sites (0.46 by 2.72 um) from y = 5.44 um, tracks on `li1` and `met1` to `met5`, 21 ports, no `GCELLGRID`, no `SPECIALNETS`, no fixed cell |
| `place-pins.tcl` | 21 ports placed on `met3`, 142 slots, I/O HPWL 590.13 um |
| `GCELLGRID` added by the script | `X 0 DO 23 STEP 1840`, `Y 0 DO 16 STEP 2720` |
| this engine, `place::global::place` | `overflow_reached` after 293 iterations, final overflow 0.09892, HPWL 645 135 DBU, 50 movable cells, 66 fillers, 62 nets, 16 bins |
| this engine, `route::flow::route` | **stopped**: `Unrouted` after 50 iterations, 10 conflicts and 5 same-net spacing gaps left ([measured for #321](#history-on-nodes-321-remains-unrouted)) |
| `ariadne-check`, OpenROAD read, GDS, SPEF | not reached: there is no routed DEF |

The placement is written before routing starts (`placed.def`, 71 placed
records: 50 cells and 21 ports). It was not checked by OpenROAD here; that
is the subject of #251.

## Reproducing

Needs `klt`, `yosys`, `docker` with the pinned OpenROAD image,
`/usr/bin/time` and an installed sky130A (`PDK_ROOT`, `~/.ciel` by default),
as the [baselines](checker-baselines.md#reproducing) do. The work directory
takes the PDK copies and must be outside the repository.

```
cargo build --release -p ariadne-pnr --example place_route --bin ariadne-check
python3 scripts/checker/run.py engine counter --work /tmp/ariadne-block \
    --engine target/release/examples/place_route --checker target/release/ariadne-check
```

The command runs the checker's floorplan steps (`synthesize`, `flatten`,
`floorplan`, `place_pins`) and runs the example
program `ariadne-pnr/examples/place_route.rs`, which reads the LEF pair
with `lef::parse` and `lef::load_cells`, places and routes with both
stages' default options, and exits 1 with the stage's typed error on
standard error in its `Display` and `Debug` forms. The latest completed attempt is recorded in
`/tmp/ariadne-block/counter/engine.json`. Its `run_directory` names the
attempt under `counter/engine-runs/`, with logs and DEFs in `build/` and
checker inputs in `submission/`. A typed placement or routing stop exits 0.
A process or I/O failure exits nonzero and leaves the previous result in
place. The baseline and its `check` command use `counter/submission/`.

`place_route` is a harness, not a command: no command places or routes a
DEF yet (#250). Had the design routed, the same command would have merged
the routed DEF with the cells' GDS views (`klt place-and-route --from-def`),
extracted its SPEF with OpenRCX (`extract-spef-def.tcl`), read it back with
OpenROAD (`import-def.tcl`), and judged it with the supplied `ariadne-check`.
Those steps were not reached from the engine's DEF.
Each was run by hand on OpenROAD's routed DEF of the same block, where it
does what it says: the merge writes `counter_from_def.gds` in 4.8 s and
reports `min_area_repair` clean and the other repairs skipped; OpenRCX
writes a SPEF of 59 554 bytes; the import prints `ARIADNE IMPORT OK
regular_nets=73 special_nets=2 connections=869`. The one warning line of
that import is `[WARNING ODB-0220] NOWIREEXTENSIONATPIN statement is
obsolete`, which the SKY130 cell LEF itself draws when OpenROAD reads it,
before the DEF; it is not a finding against the DEF. The script records
every warning and error line of its import under `openroad_import`, and
leaves judging them to the reader of `engine.json`.

## The design

[`scripts/checker/designs/counter/counter.v`](../scripts/checker/designs/counter/counter.v)
is an original 8-bit counter with synchronous reset, enable and parallel
load, and a zero flag. It is committed here under the repository's MIT
licence, pinned by SHA-256 in [`manifest.json`](../scripts/checker/manifest.json)
like the fetched designs, and listed there with no repository: `fetch`
copies it from `committed` instead of downloading it. Its `synth.json`,
`floorplan.json` and `place-and-route.json` are the SERV requests with
another top module, so `run.py baseline counter` builds an OpenROAD
reference of the same block.

## Versions and hardware

| | |
|---|---|
| Host | 8 vCPU, shared dispatch worker |
| `ariadne-pnr` | release build, rustc 1.101.0 (4fe83d837 2026-12-22) |
| `klt` | `0.10.15.dev183+ge5995b9c21b3` for the engine run, then `0.10.15.dev437+g99c35f732e61` after the host reprovisioned it; the manifest pins `0.10.14` |
| Yosys | `0.67+post` (git sha1 b8e7da6f40ae8f552c116bf6c359b07c6533e159) |
| OpenROAD | `26Q3-1510-g6cb3f2b704`, through the image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b` |
| PDK | sky130A of `open_pdks f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`, its three files at the SHA-256 the manifest pins |

## Run time and memory

One run of each step, from `/usr/bin/time` and the container's cgroup peak
as [`run.py`](../scripts/checker/run.py) measures them for the baselines.
The last row is instead one run of the release `place_route` on the first
run's `routable.def` under `/usr/bin/time`, built at `8d759e8` with rustc
1.101.0 (4fe83d837 2026-12-22), on another host than the other rows: a
16-vCPU Intel Xeon Platinum 8488C dispatch worker shared with other work, at
a load average of about 17.

To repeat that measurement, build the engine and generate its inputs from the
same revision. Its runner adds the explicit GCell grid to `routable.def`.
The current runner passes `floorplan.def` directly to the engine, which derives
its own grid. From the repository root, with the prerequisites under
[Reproducing](#reproducing), run

```sh
revision=8d759e837754081d7534eb1522f6a43b0f5413f5
git fetch origin "$revision"
src=$(mktemp -d ../ariadne-255.XXXXXX)
git worktree add --detach "$src" "$revision"
cd "$src"
cargo build --release --locked -p ariadne-pnr --example place_route --target-dir target
block=$(mktemp -d /tmp/ariadne-255.XXXXXX)
python3 scripts/checker/run.py engine counter --work "$block" \
    --engine target/release/examples/place_route

attempt=$(python3 -c 'import json, sys; print(json.load(sys.stdin)["run_directory"])' < "$block/counter/engine.json")
run="$block/counter/$attempt"
/usr/bin/time -f '%es %MKiB' target/release/examples/place_route \
    --technology "$run/submission/tech.lef" --cells "$run/submission/cells.lef" \
    --def "$run/build/routable.def" --placed "$block/placed.def" --routed "$block/routed.def" \
    --place-report "$block/place.json" --route-report "$block/route.json"
```

At that revision the timed command writes `placed.def`, then exits 1 with the
`Unrouted` stop in [step 3](#3-fifteen-input-pins-had-no-access-fixed). The
timer reports
elapsed seconds and peak resident memory in KiB. Check that the replay used
the recorded grid and reproduced the setup run's placement with

```sh
grep -Fx 'GCELLGRID X 0 DO 23 STEP 1840 ;' "$run/build/routable.def" &&
grep -Fx 'GCELLGRID Y 0 DO 16 STEP 2720 ;' "$run/build/routable.def" &&
cmp "$run/build/placed.def" "$block/placed.def"
```

| Step | Time | Host peak / OpenROAD peak |
|---|---|---|
| `klt synthesize` | 4.14 s | 216 MiB / - |
| Yosys `flatten` | 0.21 s | 47 MiB / - |
| floorplan | 3.01 s | 142 MiB / 66 MiB |
| `place-pins.tcl` | 0.74 s | 31 MiB / 45 MiB |
| `place_route` (place, then stop at route), first run | about 2 s | not measured |
| `place_route` (place, derive inputs, then stop), for #255 | 3.10 s | 538 MiB / - |

## What stopped the router, in order

Each stop is a typed error of the engine on the same DEF, each found by
running the flow again after the one before was fixed.

### 1. No routing layer had a spacing (fixed)

`Inputs(IncompleteGrid { cause: EmptyGraph, findings: [spacing_unverified on li1, met1, met2, met3, met4, met5] })`.

Every routing layer of the SKY130 technology LEF declares its spacing as a
`SPACINGTABLE` of parallel run lengths, with the plain `SPACING` rules it
replaces left in comments; the reader kept plain `SPACING` alone and counted
the table as omitted, so `route::inputs` left every routing layer out of the
graph. The reader now keeps a `SPACINGTABLE PARALLELRUNLENGTH` with its
run lengths and `WIDTH` rows in `lef::SpacingTable` and writes it back.
At the default wire width the table gives 0.17 um on `li1`, 0.14 um on
`met1` and `met2`, 0.3 um on `met3` and `met4`, and 1.6 um on `met5`.
The corrected router searches to the largest spacing on the layer and
uses both shapes' widths to check clearance. It takes the largest spacing
over the applicable widths and all run lengths, including plain rules.
The `INFLUENCE`, `TWOWIDTHS` and
`ORTHOGONAL` tables stay omitted. Tests: `a_spacingtable_of_parallel_run_lengths_is_kept_and_written_back`
in `tests/lef_omissions.rs`, `a_spacingtable_of_parallel_run_lengths_is_the_layer_spacing`
in `tests/detailed_inputs.rs`, and the installed pair check of
`tests/lef_installed_pair.rs` on the SKY130 pair.

### 2. The conflict build exceeded its budget of probes (fixed)

`Inputs(WorkLimit("conflict comparisons"))`.

`route::inputs::derive` builds every move of the detailed graph over the
whole die and finds the pairs of moves that would conflict, through a
spatial index of cells. A probe is one index entry a shape's clearance box
meets. The build was bounded by 8 × 2²² = 33 554 432 probes.

The graph holds 537 716 shapes in 225 097 moves. The shapes are dense because
every crossing of two routable layers carries a via move and every wire
segment between two crossings a wire move, over six routing layers at pitches
of 0.34 to 0.46 um. Sizing the index's cells per layer (#252,
`bins_floor_the_cells_of_each_layer_by_its_own_step`) was not enough. Measured
for #255 on `a4e618d`, which searches to the largest spacing of each layer,
with the limits lifted:

| Conflict build | Count | Budget |
|---|---|---|
| probes as charged then | 94 215 240 | 33 554 432 |
| probes of entries of later moves alone | 47 134 897 | 67 108 864 |
| conflict pairs, different-net and same-net | 2 953 959 + 602 970 | 4 194 304 |

Two changes, since neither is enough alone:

- **A cheaper broad phase.** Half the probes met a move's own entries or
  those of earlier moves and were then discarded. Each index cell lists its
  entries in move order, so the build now starts at the first entry of a
  later move. The pairs found are the same: on this block, the same lists in
  the same order as the old build with its limit lifted.
- **A larger budget for this build alone**, 16 × 2²² = 2²⁶ probes, about 1.4
  times what this block needs. The other comparisons of `route::inputs`
  keep 2²⁵.

The build stays bounded by a count, and the pair limit of 2²² is unchanged.
This block uses 85 percent of it, so a somewhat larger block would be expected
to stop at `TooManyConflicts` (the guided flow now builds less, [below](#the-graph-limited-to-the-guides-271)). Tests:
`conflict_probes_are_charged_for_later_moves_alone` and
`a_dense_conflict_build_exceeds_the_shape_budget_and_completes` in
`src/route/inputs.rs`.

### 3. Fifteen input pins had no access (fixed)

`Unrouted { iterations: 0, .. }`, with 14 nets left out: no candidate reached
(`pin_inaccessible`) `_90_/D`, `_89_/D`, `_88_/D`, `_87_/D`, `_85_/D`,
`_86_/D`, `_84_/D`, `_83_/D`, `_67_/A2`, `_58_/A1`, `_58_/B1`, `_58_/B2`,
`_53_/A2`, `_58_/C2` and `_64_/C`.

All of them had one cause. Each pin is `li1` metal about as narrow as a via
pad or not much wider, with other metal at or near the minimum spacing, and no
vertical `li1` track is close enough to its middle: the 0.17 um square of a
wire or via centred on the track leaves the pin and comes within 0.17 um of
that metal. The `D` pin of `dfxtp_1` is 0.28 um wide with the cell's
obstruction exactly 0.17 um to its right, and the track through it is 0.04 um
from that edge. Every track, via, jog and pin candidate needs `li1` metal
centred on a track, so generation produced nothing; the filter in
`finish_terminals` had nothing to remove.

The pins do hold a via that is not on the track. `route::inputs` now adds, for
a terminal with no other candidate, a via up to `met1` whose lower pad lies
inside the pin, on a `met1` track, with a `met1` wire back to a stop
(`AccessKind::Offset`; its cut, upper pad and wire pass the same clearance
check as other attachments). All 15 pins now have candidates and all 62
signal nets enter routing. Tests:
`a_pin_narrower_than_its_track_wire_is_reached_by_a_via_off_the_track` and
`an_off_track_via_clears_metal_above_and_stays_inside_the_pin` in
`tests/detailed_inputs.rs`.

### 4. The supply model refused the non-preferred tracks (fixed)

`Supply(TrackAxis { statement: 1, layer: "li1" })`: the floorplan DEF states
`TRACKS` in both directions on every layer, which `route::supply` rejected.
Supply now takes a layer's capacity from the tracks across its direction and
ignores the others (#277). Test: `tracks_on_the_other_axis_supply_nothing` in
`tests/route_supply.rs`.

### 5. The route guide comparison limit (fixed)

`Detailed(TooManyGuideChecks)`: the detailed router refused the design. It
allows 2²⁵ = 33 554 432 rectangle comparisons per run to check moves against
the nets' guides, and compared each move again every time a search reached
it, in every negotiation iteration. A net's guide does not change during a
run, so the router now compares a move once per net and keeps the answer
(#287). That change left the limit and its unit as they were; #316 has since
[raised it](#serv-in-the-router-316) to 2²⁸ for SERV. It is still a typed
error to exceed it.

Measured on 2026-12-29 on the engine's `placed.def` with
`examples/route_graph`, the limit lifted in a scratch build for "before":

| Comparisons in one run of the guided search, 50 iterations | Before | After |
|---|---|---|
| graph limited to the guides (the flow's) | 302 078 075 | 1 673 122 |
| whole-die graph, same guides | 302 472 693 | 1 678 058 |

Before the change the first iteration took about 4.5 million and each later
one about 4 to 7 million. On each graph the whole `Routing` value (moves,
findings, per-iteration history and expansions) is the same before and after.
Tests: `guide_comparisons_do_not_grow_with_negotiation_iterations` and
`more_distinct_guide_comparisons_than_the_limit_are_a_typed_error` in
`tests/detailed_route.rs`.

To repeat the "before" count, set `MAX_GUIDE_CHECKS` to `usize::MAX` at
`992bf52`, print `MAX_GUIDE_CHECKS - guide_budget` at the end of
`route::detailed::route`, and run the `route_graph` command
[below](#the-graph-limited-to-the-guides-271) on the counter. The whole-die
row also needs `route_graph` to pass the inputs of `inputs::derive` to
`route_guided` with the guided build's regions.

### 6. The detailed route does not converge (remains)

`Unrouted { iterations: 50, left_out: [], .. }`: no net is left out, and the
findings are 3 `Inaccessible` terminals (terminal 1 of nets 29, 54 and 57),
12 `SharedNode` and 5 `Conflict`. It is the stop of the flow on
`floorplan.def`, unedited, in a run of the command under
[Reproducing](#reproducing) on 2026-12-29 (release build, rustc 1.101.0,
`klt 0.10.15.dev961+ged0128f4ade4`, a shared 16-vCPU dispatch worker); two
runs gave the same error. The causes have not been investigated.

### Beyond it, measured before the supply fix

These were measured for #267 on a copy of the DEF with the non-preferred
`TRACKS` statements removed by hand, and were not measured again. They are
diagnostics, not results of the flow:

- `route::inputs::Inputs::route`, unguided, on all 62 signal nets does not
  converge: 18 conflicts and shared nodes after 50 iterations, 11 after 500
  (unverified-rule notices not counted).
- On the 14 nets of the 15 pins alone (32 nets derived, since other pins
  assigned to nets remain), 500 iterations leave two conflicts, both between
  `_10_` and `_19_` at attachments of neighbouring `_58_` pins, which have one
  `met1` track to share. Leaving out either net, the rest routes in 2 or 3
  iterations. OpenROAD `drt::check_drc` on those two DEFs reports only
  `Metal Spacing` on `met1` and `met2`, each naming a single net: notches
  between via pads on adjacent tracks, which the engine already lists as
  unverified same-net spacing. Since #285 such a gap fails the run.

So routing the block still needs the convergence of the detailed route. Via
rules and timing on a
completely routed block are unknown.

### Diagnosed and partly fixed (#315)

Measured on 2026-12-29 on `a4320d5` with a scratch diagnostic over
`flow::guided_inputs` and `Inputs::route_guided`.

- **The three inaccessible terminals: the guide excludes them.** Each of nets
  29, 54 and 57 joins without its guide and fails alone inside it. The guide
  holds `li1` or `met1` where the path needs `met2`, and the cells' own `li1`
  blocks the way. The second attempt of the flow opens those guides.
- **Same-net notches**, mostly two vias of one net on adjacent tracks, were
  about 25 of some 30 violations left in runs with every guide opened and a
  stronger history. The wiring now fills those between two shapes of the route
  where the fill stays in the guide and the joined conductor clears nearby
  metal at its applicable spacing tier. The figures below predate the guide
  and clearance checks.
- **Pin access.** `A1`, `B1`, `B2` and `C2` of `_58_` share one `met1` track,
  and no combination of their candidates and on-grid vias up was found for
  `B1`. The second attempt adds a `met2` track through each such pin.
- **Cost schedule (remains).** With the three changes and the default
  schedule, the run still stops after 50 iterations with 112 findings and no
  inaccessible terminal (two runs, same output). The 20 listed are 13
  `SharedNode` and 7 `Conflict`; the other 92 were not classified. In scratch
  runs with all guides opened, stronger history and 300 iterations, 2 to 5
  conflicts remained, so no setting tried routes the block.

The DEF is therefore not routed, and `ariadne-check` and OpenROAD's DRC check
were not run on it.

### History on nodes (#321, remains unrouted)

Measured on 2026-12-29 on a shared 16-vCPU dispatch worker (load average
about 40), rustc 1.101.0 (4fe83d837 2026-12-22),
`klt 0.10.16.dev346+g0863f12a16ff`, with the flow's default options on the
`floorplan.def` generated by the command under [Reproducing](#reproducing).

| Findings after the second attempt's 50 iterations | Before (`bb9d90c`) | After |
|---|---|---|
| `SharedNode` | 20 | 0 |
| `Conflict` | 37 | 10 |
| same-net spacing gaps | 9 | 5 |
| unjoined terminals | 0 | 0 |
| total | 66 | 15 |
| omitted from the displayed 20 | 46 | 0 |

The breakdown before the change comes from a temporary print of the whole
finding list in `route::flow`; the error itself shows 20. Two runs of
`place_route` after the change printed the same error. The run still stops
with `Unrouted`, so no `routed.def` is written, and `ariadne-check` and
OpenROAD's DRC check were not run.

Two causes were demonstrated, both in how the negotiation builds history:

- **History on one move is diluted.** A node carries many moves that draw
  nearly the same metal, among them ten via variants from `li1` to `met1`.
  One unit of history on the move in violation, against base costs of several
  hundred database units, left the net free to step to a sibling variant.
  `Options::node_history_increment` (default 30) now adds history to the
  nodes of a different-net violation.
- **Same-net cut conflicts were priced at one unit.** No present-use factor
  applies to them. Their history now grows by the increment times the move's
  cost, as it already did for spacing gaps.

Tests: `node_history_moves_a_net_off_a_resource_another_cannot_leave` in
`tests/detailed_route.rs` and
`a_same_net_conflict_is_priced_on_the_scale_of_move_costs` in
`src/route/detailed.rs`.

**What is left.** Scratch runs on these inputs, with changes that are not in
the code, varied the node increment, the present-factor cap, the iteration
limit (up to 900), net order and selective rerouting. None routed the block.
The best ended with 2 findings, both same-net spacing gaps, and the same
gaps recurred across settings. Why negotiation cannot remove them has not been
established; inspecting the two shapes and the rejected fill of each is the
next step.

## The graph limited to the guides (#271)

Since #271 the guided flow builds moves in the nets' guides and in pin
access regions. These regions cover 16 track steps on each pin's layer
(more where a via pad or a jog reaches farther) and the upper-layer stops of possible off-track vias
(`route::inputs`, *Regions*). The kernel limits are unchanged and count
what is built. Measured on 2026-12-29 at `77d1c93` with rustc 1.100.0 on a
16-vCPU shared dispatch worker, on the engine's `placed.def`:

| Counter, 62 nets | Whole die (before) | Guided (after) | Limit |
|---|---|---|---|
| nodes | 68,424 | 50,708 | 1,048,576 |
| moves | 225,456 | 91,742 | 1,048,576 |
| shapes | 538,446 | 224,902 | 4,194,304 |
| conflict pairs, different-net | 2,963,110 | 859,305 | |
| conflict pairs, same-net | 605,235 | 323,180 | |
| conflict pairs, total | 3,568,345 | 1,182,485 | 4,194,304 |

All 62 nets have access at every terminal. The graph's size on the counter
no longer stands between it and a routed DEF. The guided detailed search
over those nets then stopped at `TooManyGuideChecks`, on the whole-die graph
and on the built one alike; that limit is [step 5](#5-the-route-guide-comparison-limit-fixed).

**SERV did not fit at that revision** (see
[SERV in the router](#serv-in-the-router-316)). On the placement of
[SERV on SKY130](placement-serv-sky130.md) (591 cells, a 146.79 um die),
access derivation and the global route finish, and the guided input
derivation stops with the typed `Inputs(Kernel(TooManyMoves))`: its guides
cover more than 2^20 moves. The whole-die derivation stops with
`Kernel(TooManyMoves)`. Both runs of each block printed the same bytes.

To reproduce, from a checkout of `77d1c93` with the prerequisites under
[Reproducing](#reproducing):

```sh
cargo build --release -p ariadne-pnr --bin ariadne-place --bin ariadne-metrics \
    --example place_route --example route_graph --target-dir target
work=$(mktemp -d /tmp/ariadne-271.XXXXXX)
python3 scripts/checker/run.py engine counter --work "$work/counter-run" \
    --engine target/release/examples/place_route
python3 scripts/checker/run.py place serv --work "$work/serv-run" \
    --placer target/release/ariadne-place --metrics target/release/ariadne-metrics

counter=$(echo "$work"/counter-run/counter/engine-runs/attempt-*)
serv=$(echo "$work"/serv-run/serv/placement-runs/attempt-*)
for pair in "$counter $counter/build/placed.def" "$serv $serv/placement/engine/placed.def"; do
    set -- $pair
    target/release/examples/route_graph \
        "$1/submission/tech.lef" "$1/submission/cells.lef" "$2"
done
```

On the committed routing fixture the DEF and report of `ariadne-route` are
byte for byte those of the whole-die build at `01bd911`: no change in
wirelength or via count.

## SERV in the router (#316)

SERV's guided graph was too large for two reasons. It has 1,204,209 moves,
over the former limit of 2²⁰, and 16,844,981 conflict pairs, four times the
limit of 2²². The pairs were also the memory: with the limits lifted in a
scratch build of `a4320d5`, listing them took a peak of 4.63 GiB.

The search does not need the pairs listed. For each move it prices it needs
the number of other nets' routes in conflict with it, and a run can keep that
number by adding the conflicts of each move a route takes. So a build limited
to regions now lists no pair: its graph derives a move's conflicts from the
drawn shapes when a route first takes the move, and memory follows the
routes. The routing is the same as with listed pairs. The whole-die build
(`inputs::derive`) still lists them. Tiles or net groups would have split the
negotiation; this keeps it whole.

### The size of the guided build

`examples/route_graph` on the placed DEF. A move has one cause, the first that
applies:

- **Guide**: all its nodes are in the union of the nets' guides.
- **ExtraLayer**: all its nodes are in the regions, but only counting the
  layers opened beside the layer of a net whose candidates lie on one layer.
- **PinAccess**: some node is in a pin access region, or the move is a
  terminal's attachment.

The overlap is the column *also pin access*: moves counted under Guide or
ExtraLayer that have a node in a pin access region. A via counts on its bottom
layer. A conflict pair is counted once, with whichever of its two moves has
the later cause in that list, the lower move in graph order on a tie. No via
is already drawn, and `met5` holds no move.

| Layer, cause | Moves | also pin access | Shapes | Different-net pairs | Same-net pairs |
|---|---|---|---|---|---|
| `li1` Guide | 295,030 | 291,347 | 740,920 | 3,379,960 | 1,524,940 |
| `li1` PinAccess | 235,988 | | 592,821 | 2,292,853 | 1,267,395 |
| `met1` Guide | 364,737 | 116,411 | 903,447 | 4,857,384 | 538,710 |
| `met1` ExtraLayer | 3,036 | 2,340 | 7,716 | 41,406 | 4,680 |
| `met1` PinAccess | 33,066 | | 99,591 | 609,504 | 110,093 |
| `met2` Guide | 184,382 | 34,425 | 353,912 | 895,055 | 169,530 |
| `met2` ExtraLayer | 1,065 | 1,065 | 3,195 | 6,760 | 2,130 |
| `met2` PinAccess | 34,701 | | 93,281 | 582,041 | 56,980 |
| `met3` Guide | 31,178 | 5,640 | 40,158 | 274,145 | 8,980 |
| `met3` ExtraLayer | 321 | 87 | 321 | 3,408 | 0 |
| `met3` PinAccess | 17,793 | | 46,561 | 180,606 | 27,920 |
| `met4` Guide | 2,912 | 0 | 2,912 | 10,501 | 0 |
| **Total** | **1,204,209** | **451,315** | **2,884,835** | **13,133,623** | **3,711,358** |

The 846,754 nodes are the whole cropped window, built or not. By the same
causes (a node in none of the regions is *unused*):

| Layer | Guide | ExtraLayer | PinAccess | unused |
|---|---|---|---|---|
| `li1` | 73,381 | 0 | 48,819 | 84,512 |
| `met1` | 95,997 | 702 | 598 | 109,199 |
| `met2` | 100,129 | 0 | 3,348 | 103,235 |
| `met3` | 26,985 | 321 | 2,467 | 73,475 |
| `met4` | 2,948 | 0 | 0 | 100,084 |
| `met5` | 0 | 0 | 0 | 20,554 |

### The search

All 696 nets of the inputs have access at every terminal; none is left out.
The guided search runs its 50 iterations and does not converge. The first
pass over all 696 nets leaves 41 terminals unjoined and 12,951 violations.

| Over the 50 iterations | Used | Limit |
|---|---|---|
| conflict entries held for used moves | 1,694,033 | 16,777,216 |
| shape comparisons to derive them | 77,880,776 | 268,435,456 |
| guide comparisons | 87,357,525 | 268,435,456 (was 33,554,432) |

These three were printed by a temporary line at the end of
`route::detailed`'s run, which is not committed.

The limits that changed:

| Limit | Was | Is | Counts |
|---|---|---|---|
| `MAX_MOVES` | 2²⁰ | 2²¹ | per graph, as before |
| `MAX_GUIDE_CHECKS` | 2²⁵ | 2²⁸ | per run, as before |
| `MAX_HELD_CONFLICTS` | new | 2²⁴ | per run: entries of the moves routes have used |
| `MAX_HELD_CONFLICT_PROBES` | new | 2²⁸ | per run: comparisons spent on those moves |
| `MAX_CONFLICTS` | 2²² | 2²² | per graph, listed pairs only |

The shape and index budgets of the input build scale with `MAX_MOVES`. The
two raised limits are not where the memory was: the moves of SERV fit in the
bound below, and `MAX_GUIDE_CHECKS` bounds the work of checking each net's
moves against its own guide, of which SERV's first pass alone takes 82.7
million. The whole-die derivation of SERV still stops with `TooManyMoves`.

### Time and memory

Measured on 2026-12-29 with rustc 1.100.0, release build, on a shared
16-vCPU worker (Xeon Platinum 8488C, 30 GiB) under a load average of 60 to 80, so the times are
rough. `ariadne-route`, the flow without the placement stages, on the placed
DEF of each block; "base" is `a4320d5`. Peak is the maximum resident set size
of `/usr/bin/time -v`.

| Block | Build | Time | Peak | Result |
|---|---|---|---|---|
| counter | base | 7.7 s, 7.7 s | 220 MiB | `Unrouted` after 50 iterations |
| counter | #316 | 20.0 s, 5.4 s | 89 MiB | the same error, byte for byte |
| SERV | base | 15.5 s | 545 MiB | stops in input derivation: more than 1,048,576 moves |
| SERV | #316 | 6 min 50 s, 6 min 30 s | 1,065 MiB | `Unrouted` after 50 iterations |

SERV fits within **2 GiB** by this command. `route_graph`, which also splits
and counts the pairs, peaks at 2.27 GiB on SERV. Two SERV runs printed the
same error, byte for byte.

**The next stop is convergence.** After 50 iterations SERV has 6,811
findings, so the flow writes no DEF. The first 20, which the error prints, are
all `Inaccessible` terminals. Their causes, and the mix of the rest, have not
been investigated.

To reproduce, from this revision, prepare `$counter` and `$serv` with the
commands under [the graph limited to the guides](#the-graph-limited-to-the-guides-271), then:

```sh
cargo build --release -p ariadne-pnr --bin ariadne-route --example route_graph \
    --target-dir target
for def in "$counter $counter/build/placed.def" "$serv $serv/placement/engine/placed.def"; do
    set -- $def
    /usr/bin/time -v target/release/ariadne-route --lef "$1/submission/tech.lef" \
        --lef "$1/submission/cells.lef" --def "$2" --def-out "$work/routed.def"
done
target/release/examples/route_graph "$serv/submission/tech.lef" \
    "$serv/submission/cells.lef" "$serv/placement/engine/placed.def"
```

## The OpenROAD reference

`run.py baseline counter` routes the same floorplan with OpenROAD, and
`run.py check counter` judges it. On this host the verdict is `unverified`:
`inputs_unchanged`, `def_netlist_agree` and `placement_legal` pass, and
`equivalence`, `nets_routed`, `power_connected` and `drc_clean` are
`tool_version_mismatch`, since the manifest pins `klt 0.10.14` and the host
has a later development build. With the request's `klt` pin set to the
installed build, the same submission is **`pass`**: all seven gates pass,
each through `klt`, and all nine metrics are measured, the first design
here for which `klt sta` lists enough to settle the parasitics
([why the others stay unverified](checker-baselines.md#why-the-metrics-are-unverified)).

| | OpenROAD, `counter` |
|---|---|
| `klt place-and-route` to `route` | 74.13 s, 170 MiB host / 590 MiB container, 0 route DRC violations |
| `ariadne-check` | 4.9 s and 4.5 s, two identical reports |
| `cell_area_um2` | 510.4896 |
| `routed_wirelength_um` | 1357.85 |
| `setup_wns_s`, `setup_tns_s` | 1.82464e-08, 0 |
| `hold_wns_s`, `hold_tns_s` | 6.78e-12, 0 |
| `power_w` | 3.58e-05 |
| `max_capacitance_violations`, `max_transition_violations` | 0, 0 |

The check ran with `klt 0.10.15.dev437+g99c35f732e61`, the build the host
provisioned during this session; the engine run above had
`klt 0.10.15.dev183+ge5995b9c21b3`. Yosys and OpenROAD are as in the table
of versions. This reference shows the checker's machinery judges this
block completely, so the engine's routed DEF will get a full verdict when
there is one.

## Choices recorded

- **The `GCELLGRID` is the engine's.** The floorplan DEF has none, so
  `route::flow::route` derives one by the rule of
  `route::supply::derived_gcell_grids` and writes it into `routed.def`; the
  engine's input is `floorplan.def` as OpenROAD wrote it. The run in the
  table above predates this: its script added a 1.84 by 2.72 um grid. The
  runs for #267 and #277 pass `floorplan.def` as written.
- **No power.** The floorplan has no supply wiring and no `SPECIALNETS`,
  and the engine routes signal nets alone, so a routed DEF would have
  carried no supply. `power_connected` would have been judged as found.
- **The checker's pins.** `request()` writes the manifest's `klt 0.10.14`,
  so a check run on this host holds every gate that needs `klt`
  `unverified` as `tool_version_mismatch`, as the OpenROAD reference shows.
  The `pass` above is from a copy of that request with the installed build
  pinned; no gate was loosened. No check ran on the engine's DEF.
