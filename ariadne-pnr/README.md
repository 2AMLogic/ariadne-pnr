# ariadne-pnr

A from-scratch, MIT-licensed Rust physical implementation engine — LEF/DEF data model, analytical global placement, legalization, clock-tree synthesis, and detailed routing — exposing deterministic JSON cost and congestion surfaces to AI hardware agents.

See the [workspace README](../README.md) for the architecture and plan.

## OpenROAD import check

The SKY130-like fixture set in `tests/fixtures/sky130_like` is a routed design that OpenROAD reads end to end. With `openroad` on `PATH`, run from this directory:

```
openroad -no_init -exit tests/openroad-import.tcl
```

The script reads `technology.lef`, then `macros.lef`, then `design.def`, lists every imported net with its connection count, and exits 0 after printing:

```
ARIADNE IMPORT OK regular_nets=4 special_nets=2 connections=20
```

Recorded with OpenROAD `26Q3-1510-g6cb3f2b704` on the committed fixture: `Created 4 nets and 7 connections.`, `Created 2 special nets and 9 connections.` and `Finished DEF file: design.def.`, with no warning or error lines. `cargo test -p ariadne-pnr --test front_end_roundtrip` runs the same script and fails on any `[WARNING]` or `[ERROR]` line or on a changed net count; without an `openroad` binary the test is skipped. A connection to a pin its macro does not declare (`ODB-0158`), a via that does not touch its wire (`ODB-0108`) and a via whose layers OpenROAD cannot resolve (`ODB-0242`) each produce such a line, so the test also guards the routed topology.

## SG13G2-like set

`tests/fixtures/ihp_sg13g2_like` is an original set for an `ihp-sg13g2`-like
process: a technology LEF with the seven routing layers `Metal1` to `Metal5`,
`TopMetal1` and `TopMetal2` and a via between each adjacent pair, six cell
abstracts on the 0.48 by 3.78 micron site, a placement-ready DEF of an
eight-stage shift register with its supply wiring, a CTS request, a layer map
and a DRC deck. Database unit, site, layer directions, pitches, widths,
spacings, cut sizes and enclosures are those of
[IHP-Open-PDK](https://github.com/IHP-GmbH/IHP-Open-PDK) revision
`e73adb4045731ddec21634146d536380057f6a26`
(`ihp-sg13g2/libs.ref/sg13g2_stdcell/lef/`, Apache-2.0). No file, cell or via
is copied from it, and no PDK is needed to run the tests:

```
cargo test -p ariadne-pnr --test sg13g2_flow -- --nocapture
```

The test round-trips the set; runs `global::place`, `metrics`,
`cts::buffer::insert`, `legalize::fill` and `route::flow::route`, with
`legalize::verify` legal after each placement or routing stage; and requires
the `nets_routed` and `power_connected` gates of `ariadne-check` to pass.

- **OpenROAD** `26Q3-1510-g6cb3f2b704` reads the committed set
  (`regular_nets=15 special_nets=2 connections=63`) and the routed DEF
  (`regular_nets=16 special_nets=2 connections=141`) with
  `tests/routed-import.tcl`, with no warning or error line.
- **`klt drc`** (`klt 0.10.15.dev961+ged0128f4ade4`, KLayout `0.30.12`) on the
  `gds::route_geometry` stream, which has shapes on all 13 layers, reports
  zero violations and no skipped rules with `route.drc`. A second
  `TopMetal2` strap 1 micron from the first is flagged `topmetal2.space.1`.

Limits of this result:

- No `TRACKS` statement names `Metal1`, so signals are planned from `Metal2`
  up. With `Metal1` in the coarse grid the flow does not route the set (#286).
- The fixture declares the published minimum `AREA` of `Metal1` to `Metal5`,
  `route.drc` checks it, and OpenROAD's `drt::check_drc`
  (`tests/routed-min-area.tcl`, same version) reports no `Min Area` violation
  on the routed DEF. Its supply via stacks reach the area with bars written
  by hand: `ariadne-power` does not model `AREA`. `MAXWIDTH`, `MINIMUMCUT`,
  density, antenna and adjacent-cut rules are left out.

## Installed PDK pair check

No PDK file is part of this repository. `cargo test -p ariadne-pnr --test lef_installed_pair` reads one unmodified technology LEF and cell LEF pair from an installed PDK through `lef::parse` and `lef::load_cells` when `ARIADNE_LEF_TECHNOLOGY` and `ARIADNE_LEF_CELLS` name the two files, asserts a nonzero macro count and, with `-- --nocapture`, prints the macro count, the macro classes and every omitted statement with the file its span belongs to. With neither variable set the test prints a message and returns; such a run shows only that the test built, not that any library reads.

On the installed `gf180mcuD` seven-track library, the reader loads 229 cells.
The engine places the 55-cell counter and OpenROAD accepts its placement.
See the [GF180MCU counter run](../docs/counter-gf180mcu.md) for the file pins,
omitted statements and reproduction command.

### Polygons in vias and pins

DEF 5.8 and LEF 5.8 allow `POLYGON` shapes, which this crate reads and writes. OpenROAD `26Q3-1510-g6cb3f2b704` treats the three placements below differently, so the SKY130-like set uses a `RECT` of the same extents in each and keeps polygons everywhere else:

| Placement | OpenROAD `26Q3-1510-g6cb3f2b704` | Crate coverage |
|-----------|----------------------------------|----------------|
| `+ POLYGON` in a DEF `VIAS` entry | Refuses the file: `[WARNING ODB-0126] error: POLYGON in via is unsupported`, then `[WARNING ODB-0003] ERROR (DEFPARS-6010)` at the entry's `;` and `[ERROR ODB-0421] DEF parser returns an error!` | `vias_and_routes_round_trip` in `tests/def_routing.rs` |
| `POLYGON` plate in a LEF `VIA` | Counts the via (`created 8 layers, 3 vias`) but drops the plate from its layer stack: `S2_Cut2_S3` got `top=Cut2` instead of `top=S3`, so a route naming it from S3 failed with `[WARNING ODB-0242] Can not determine which direction to continue path` and `[ERROR ODB-0421]` | `tests/lef_technology.rs`, and the GF180-like and ASAP7-like sets |
| `+ POLYGON` on a DEF pin | Refuses the file: `[WARNING ODB-0126] error: polygons in pins are not supported`, then `[WARNING ODB-0003] ERROR (DEFPARS-6010)` and `[ERROR ODB-0421]` | `tests/def_connectivity.rs`, and the GF180-like and ASAP7-like sets |

The import check reads the fixture as committed and rewrites nothing. The GF180-like and ASAP7-like sets carry DEF pin polygons, so OpenROAD stops in their `PINS` section; they are not import references yet.

### Blockages and component options

`cargo test -p ariadne-pnr --test def_constraints` has OpenROAD read a written DEF with blockages, regions, groups and component options, and fails on any `WARNING` or `ERROR` line. OpenROAD `26Q3-1510-g6cb3f2b704` refuses `+ EEQMASTER` and `+ ROUTEHALO` on a component and `+ MASK` on a blockage as unsupported, so the test takes those three out first; `component_options_read_in_any_order_and_round_trip` and `blockages_regions_and_groups_round_trip` cover them. The same version omits `EXCEPTPGNET` and layer blockage polygons from a DEF it writes.

## Routing

`ariadne_pnr::route::flow::route` takes a placed DEF design with its LEF
library and returns the design with the `+ ROUTED` wiring of every signal
net added and a report of the schema `ariadne-pnr/route/1`. A DEF without a
`GCELLGRID` gets one derived from its `DIEAREA`, `TRACKS` and `ROW`s by
`route::supply::derived_gcell_grids`, written into the routed DEF:
`Options::gcell_size` (`ariadne-route --gcell-size X Y`, DEF database units)
sets the cell size, and without it each cell spans three steps of the finest
tracks on each axis, its height at most the row pitch. The lines start at the
die's lower left corner and the last cell widens to end on the far edge. A
grid the DEF declares is used unchanged, a grid on one axis is refused, and
the report's `grid.source` says `read` or `derived`, with the steps of a
derived grid. Cells much larger than the default can leave a net whose
terminals share one cell without a path. Each terminal of
a net is one GCell of that grid, `route::global` routes the
cells on the capacity grid `route::supply` derives from the tracks, the
blockages, the obstructions of the placed components and the wiring of
`SPECIALNETS`, `route::flow::guides` turns each net's tree
of grid edges into closed rectangles in database units, and `route::inputs`
routes each net inside its guide on its track graph, each layer held to its
own guide cells grown by one GCell. The module
documentation gives the stages, the guides, the wiring it writes and what
each refusal names. The flow returns an error if the coarse route fails to
converge, a required terminal stays unjoined, or retained wiring instantiates
a known-illegal via. The via error names the net, via, DEF coordinates and failed check.
The report counts unused illegal definitions under `totals.unused_illegal_vias`
and unsupported or unverified checks under `totals.unverified`.

**Minimum area.** A piece of routed metal below its layer's `AREA`, as a via
stack's middle layer or a short stub leaves, gets a `RECT` patch in a wire of
its own, clear of other nets and obstacles and inside the net's guides. The
limits:

- Patches are placed after the detailed route, which does not know `AREA`.
  No net is rerouted: where no patch is legal the flow returns
  `Error::MinimumArea`, naming the net and layer, and writes nothing.
- A patch is one rectangle, and is sized without the pin metal the piece
  touches, so the piece also passes in a stream of the route alone. Where no
  such patch is legal and the pins make up the area, the piece stays as it is.
- Retained wiring and `SPECIALNETS`, including a grid `ariadne-power` wrote,
  are not patched. `ariadne-check` reports them.
- `MINENCLOSEDAREA`, `MINSIZE` and `MINWIDTH` are not modelled.

The fixture under `tests/fixtures/routed` is a purpose-built derivative of
the SKY130-like set: a cell whose two signal pins sit on S1 tracks, a fixed
block, two top-level pins, four multi-terminal signal nets and one
single-terminal signal net. An obstacle spans GCell columns 8 to 10 and
rows 0 to 3 on every signal layer. Supply stripes in `SPECIALNETS` include
one tap down to Lok.
No `TRACKS` statement names Lok, so no signal wire is on it. `tests/route_flow.rs`
routes it and judges the wiring four ways. Run it with:

```
cargo test -p ariadne-pnr --test route_flow -- --nocapture
```

- **The flow.** Repeated runs produce byte-identical DEF and JSON. The
  three-terminal net `n1` changes layer through `S1_Cut1_S2` and has 29
  distinct (layer, column, row) guide cells before expansion. A top-level pin assigned only in `PINS` is a terminal,
  including on a net that has no connectivity record. The route for
  `n4` uses 770 DBU on S1 and 4,200 DBU on S2. In `tight.def`, two nets
  must cross the only edge between their rows. After five iterations
  `Error::NotConverged` identifies that edge with usage 2 and capacity 1.
- **The detour.** The obstacle leaves capacity zero on every signal layer
  across its GCells, the coarse tree of `n1` reaches the columns right of
  it, and no rectangle of the emitted route geometry meets it; a wire of
  `n5` seeded through it fails the same check.
- **The straps and the cells.** `route::supply` counts, each by hand in
  `the_supply_counts_placed_cell_obstructions_and_the_rails`: the `OBS` of
  the placed cells, which takes both `S1` tracks of a cell's column from
  the edges below row 2 and nothing without `PlacedObstructions::Included`;
  the `S2` rails of `vdd` and `vss`, one track of rows 0, 3 and 7; and the
  `S3` drops. Via edges stay unlimited. In
  `a_strap_that_takes_the_last_track_of_an_edge_forces_a_detour`, a strap
  over the only `S2` track between two pins takes that track from both
  direct edges, and the coarse route goes over `S1` and the next row's
  track instead: 4 vias and 4 wire edges for 0 and 2 without it, the
  guide opening 4 `S1` and 5 `S2` cells for 5 `S2` cells, while the pins
  stay reachable beside the strap. `tests/route_supply.rs` hand-counts
  parallel and transverse straps, bends, coincident points, fixed, LEF and
  generated via metal on both routing layers and each refusal.
- **`ariadne-check`** on the written DEF, with the tools named as absent so
  that only the DEF checks judge: the **`nets_routed`** gate passes both of
  its checks, `wired` and `def_geometry`, and `power_connected` passes too;
  the other gates are `unverified` for want of a netlist and tools, which is
  not a verdict on them. With every via of `n3` left out, so that its
  metals meet at nothing, `def_geometry` fails `net_open`; with a wire of
  `n5` laid over `n3`'s S1 wire it fails `net_short`.
- **OpenROAD** reads `technology.lef`, `macros.lef` and the written DEF with
  `tests/routed-import.tcl` and prints `ARIADNE IMPORT OK
  regular_nets=5 special_nets=2 connections=28`, with no warning or error
  line (OpenROAD `26Q3-1510-g6cb3f2b704`, `Created 5 nets and 8
  connections`, `Created 2 special nets and 18 connections`).
- **`klt drc`** on a stream of the written DEF's route geometry.
  `ariadne_pnr::gds::route_geometry` reads the DEF's regular and special
  wiring alone and draws each wire with its layer's `WIDTH`, each via with
  its definition and each `RECT` patch, on the layers of
  `tests/fixtures/routed/layer_map.json`; `Stream::gdsii` writes the GDSII.
  It reads no router state, so a wrong coordinate in the DEF reaches the
  stream: the deck below flagged two streamer faults that way, a wire drawn
  with the width of the layer its path started on and wires drawn at half
  their coordinates, before either reached a commit. The stream carries
  shapes on all seven layers, which `klt layers` reads back from the file.
  The via-end regression narrows an S2 pad and puts another net beside it.
  After the via, the writer starts a `NEW S2` path with zero extension. The
  clearance is 95 DBU. Continuing implicitly at the via gives 65 DBU against
  the 70-DBU spacing rule. For each encoding the test compares all seven GDS
  layers with KLayout’s direct DEF import.
  `route.drc` is an original deck of the LEF's own values, run as `klt drc
  clean.gds --engine klayout --deck-file route.drc
  --expect-rule-categories-file route.rules --negative-control fault.gds
  --format json`: the widths and spacings of `Lok`, `S1`, `S2` and `S3`, the
  spacings of `Kontakt`, `Cut1` and `Cut2`, and `S1` and `S2` enclosing
  `Cut1` by the smaller of its two overhangs, 13 rules. With `klt
  0.10.14.dev872+gb24345ab1309` and KLayout `0.30.12`, the clean layout
  passes all 13 rules with zero violations and no skipped rules. The report
  records the satisfied coverage assertion, the passed negative control
  and the deck hash in `provenance.deck`. In `fault.gds`, two coincident S1
  points of `n5` draw a 140-DBU square 10 DBU from `n3`. The deck reports
  one `s1.space.1` violation against the 70-DBU spacing rule. Moving a cut
  of `n3` by (+400, +300) DBU while keeping its pads in place triggers
  both `s1.cut1.enclosure.1` and `s2.cut1.enclosure.1`. The same rules
  flag a 4-DBU margin and accept the required 5 DBU. The stream
  contains route geometry only. The deck checks the enclosures declared
  for Cut1. Kontakt and Cut2 declare none.

## A SKY130 block

`examples/place_route.rs` is a harness, not a command: it reads a technology
LEF and a cell LEF, places a DEF with `place::global::place`, writes the
placed DEF, routes it with `route::flow::route` and writes the routed DEF and
both reports, each stage at its default options. A stage that fails prints
its typed error to standard error and exits 1.
`scripts/checker/run.py engine counter` runs it on a committed 50-cell
counter that the checker's own SKY130 steps synthesize and floorplan, and
records every outcome in `engine.json`. The engine places the block and
stops at routing with `Inputs(WorkLimit("conflict comparisons"))`;
[`docs/sky130-block.md`](../docs/sky130-block.md) gives the two defects
found on the way, the one fixed here, the one filed (#255), the versions,
the settings and the reproducing command.

## Checker

`ariadne-check REQUEST` judges a finished place-and-route submission against
the design inputs it came from and writes one deterministic JSON report; see
[`docs/checker.md`](../docs/checker.md) and the `ariadne_pnr::check` module
documentation. It needs `yosys` to read the netlists and `klt` to prove
equivalence; without either the gates that need it are `unverified`. The
fixture under `tests/fixtures/check` runs with:

```
cargo run -p ariadne-pnr --bin ariadne-check -- tests/fixtures/check/request.json
```

The exit status is 0 for `pass`, 1 for `fail`, 3 for `unverified`, 2 for a
request that does not read and 4 for a report that could not be written.

## Global placement

`ariadne_pnr::place::global::place` globally places the standard cells of a
DEF design around its fixed pins and macros and legalizes the result; the
module documentation gives the model, the inputs it refuses and the
convergence telemetry schema `ariadne-pnr/global-place/2`, which keeps at
most a bounded number of per-iteration records and reports how many it
dropped. `tests/global_place.rs` generates three synthetic benchmarks from
one fixed seed, 7: a mesh, a systolic array and random logic cones, each
with I/O pins around the die and four fixed macros, at about 400 to 600
cells and at about 2300 to 3100 cells. For each it asserts that the overflow
threshold of 10% is reached before the iteration limit, that
`legalize::verify` reports the legalized placement legal, that the written
DEF reads back unchanged, and that the legalized HPWL is at most 65% of that
of a seeded random placement through the same legalizer. Run it with:

```
cargo test -p ariadne-pnr --test global_place -- --nocapture --test-threads 2
```

Each benchmark then prints one line with its cell count, iterations, final
overflow, global-placement HPWL, legalized HPWL, baseline HPWL and the ratio
of legalized to baseline; lengths are DEF database units.

Two optional terms, both off by default and byte-for-byte neutral at zero,
compact a design with room to spare: a periphery bias on the fillers and a
cohesion term over the movable members of `GROUPS` entries without a
`REGION`; the module documentation gives each. `compact_placement_and_cohesion_on_an_under_utilized_die`
places the cones benchmark of seed 7 on a 56,000 by 56,000 DBU die, where
the 576 cells fill 23.76% of the free row area, in six groups of 96 cells,
with both terms off and with a periphery bias of 0.003 and a cohesion
weight of 5, and prints the effective density target, the stop reason, the
final overflow, the legalized HPWL, the six group fill factors, their mean
and the largest connected empty-site area of each run, with a sweep around
those weights. With the default target of 1.0 and the overflow threshold of
0.10 on the host that ran it, the disabled run stopped at overflow 0.098968
with a legalized HPWL of 2,365,212 DBU and a mean group fill of 0.622283,
and the enabled run at 0.099455 with 2,291,428 DBU and 0.671951; both are
legal with no violation. The gain is the cohesion term's: at a bias of
0.003 the periphery potential is a perturbation, and from about 0.03 upward
it packs the fillers into a ring that pushes the cells away from the
boundary pins and costs wirelength (0.3 gives 7,960,832 DBU), so treat it
as a knob to tune per floorplan rather than as a default. The metrics of
each run come from `ariadne_pnr::metrics`, whose `tightness`, `empty_sites`
and `groups` objects report those quantities on any placed design.

On a real design, `ariadne-place` places the SERV floorplan DEF of
the checker baseline on `sky130A` / `sky130_fd_sc_hd` through `place` and
`legalize::verify`; OpenROAD `check_placement` finds no violation in the
written DEF, and `ariadne-metrics`, whose `--lef` takes the technology LEF
followed by the cell LEFs, measures its HPWL at 16,950,280 DBU against
19,223,877.5 DBU of an OpenROAD placement of the same DEF
([`docs/placement-serv-sky130.md`](../docs/placement-serv-sky130.md) records
the settings, versions, hardware and reproducing command).

### Detailed placement

`ariadne_pnr::place::detail::improve` takes a legal placement and applies
local moves, global swaps and shifts and the reordering of small windows of a
row, keeping only those that lower the total HPWL that `ariadne-metrics`
reports. The result passes `legalize::verify`; a move budget bounds the run,
which is deterministic. The module documentation gives the moves, their
published sources and the constraints kept. It is off by default in
`ariadne-place`: `--detailed-placement` runs it after legalization,
`--detail-move-budget` sets the most moves tried, and the report gains a
`detailed_placement` object with the moves tried and kept and the HPWL before
and after. With `--guidance` a move must also not raise the weighted HPWL.
On the SERV floorplan it lowers HPWL from 16,950,280 to 16,669,417.5 DBU
([the record and reproducing command](../docs/placement-serv-sky130.md#detailed-placement)).

### Timing guidance

`GlobalPlaceOptions::guidance` takes the net criticality a timing analysis
exports for placement, read by
`ariadne_pnr::place::guidance::Guidance::parse` under the compatibility
contract `ariadne-pnr/chronos-guidance/1`: the unversioned guidance export
of Chronos (2AMLogic/chronos, commit `984e507`), whose `nets[]` records
state a `net_name` and a `criticality` in `[0, 1]` or `null`. A record is
matched to a net of the design by name before the placer keeps or drops a
net, a net it does not name weighs one, and a net of criticality `c` weighs
`1 + (critical_net_weight - 1) c`, 2 by default at criticality one. The
weight scales the net's smoothed wirelength and its gradient, the `lambda`
update judges the weighted wirelength, and the preconditioner counts the
weights in a cell's degree; the telemetry's `hpwl` stays the wirelength as
the pins span it. Without guidance every net weighs one and nothing
changes: `without_guidance_both_entry_points_place_as_at_0559d10` in
`tests/global_place.rs` holds both entry points, byte for byte, to the
telemetry, the targets and the legalized DEF written at commit `0559d10`.
`tests/timing_guidance.rs` reads an independently authored export for a
register-to-register path, and
`guidance_shortens_the_tight_path_of_the_multipath_fixture` places the
400-cell mesh around a tight path of five nets with three slack
alternatives, uniformly and with the tight path at criticality 1 and every
other net at 0.2, with the same options and seed. The Steiner sums of the
five nets, in half DBU from `ariadne_pnr::metrics`, were 114,200 uniform
and 79,000 guided at the default weight, on an 8-vCPU AWS dispatch worker
in a debug build; both placements are legal. Run it with:

```
cargo test -p ariadne-pnr --test timing_guidance -- --nocapture
```

### Electrical repair

`ariadne_pnr::repair::repair` is the post-placement pass that edits a
placed DEF design where a driver is overloaded, a pin breaks a drive limit
or a Steiner branch is long: it swaps the driver for the weakest stronger
cell of the same footprint among the cells the guidance groups with it, or
splits the net into a chain of non-inverting repeaters, then legalizes the
edited design with `legalize::legalize` and verifies it with
`legalize::verify`; a failure of either returns an error and no design. It
takes the timing guidance of Chronos through
`ariadne_pnr::repair::Guidance::parse`, which reads the net records,
`violations`, `cell_groups` and `buffer_cells` of the same export the
placer reads, and a `RepairOptions` with the data the guidance does not
state: the capacitance of each `(cell, pin)` in fF and of each port, the
wire capacitance in fF per DBU of Steiner wirelength, the `max_capacitance`
of a cell in fF where the guidance gives none (a candidate cell or a
repeater), the longest root-to-sink branch in DBU and the fanout limit.
The load of a net is the sum of its loads' pin capacitances and its wire
capacitance over `ariadne_pnr::metrics::steiner`'s tree; the module
documentation states the model, the compatibility contract, the edits, the
policies for special nets, `( * pin )` connections and routed wiring, and
the report schema `ariadne-pnr/repair/1`, whose `edits`, `nets`,
`violations` and `diagnostics` lists are each bounded with their total and
omitted counts and byte-identical across runs. Repeater insertion preserves
bidirectional and tristate nets by leaving their sinks connected directly.
Upsizing preserves each connected pin's LEF direction, including
`OUTPUT TRISTATE`. Both replacement and legalization check routed supply
contacts using the bounding rectangles described in the module documentation.

Without the slew model below, the report judges capacitance, wire and fanout
from the declared model and slew not at all: a `max_transition` violation is
`unverified`, never `pass`. To settle the edited nets, run the timing analysis again on the
repaired design and either read the `violations` of its guidance, or pass
that guidance to `repair` once more: a net the first pass left above its
limit or without data is judged again, `diagnostics` names each with its
code, and a net already repaired needs no further edit.
`ariadne_pnr::check` on a submission proves the netlist unchanged by
`klt equiv`.

`tests/repair.rs` runs the pass on the fixtures of `tests/repair/common.rs`
and the guidance documents under `tests/fixtures/repair`, written in the
shape of the Chronos export: an overloaded buffer takes the next drive of
its footprint and nothing moves, the FIXED and COVER cells included; a long
net becomes a chain of three repeaters whose every net holds its limit,
and after a DEF round trip each original load is still driven by the
original driver through the repeaters with one driver per net; and each
policy leaves its net alone with its diagnostic. Every figure is computed
in the test by hand from the fixture. `tests/repair_equivalence.rs` writes
the Verilog of a combinational fixture before and after both edits and runs
`klt equiv` with the engine `yosys-sequential` on the original cell library
`tests/fixtures/repair/cells.lib`: with `klt 0.10.14.dev14+g05cb9a93fdbc`
and Yosys `0.67+post` on an 8-vCPU AWS dispatch worker, the repaired
netlist is `status: "equivalent"` (exit 0), a copy whose second repeater is
written as an inverter is `status: "counterexample"` with
`confirmed_by_simulation: true` (exit 3), which `ariadne-check` judges
`not_equivalent`, and the original against itself is `equivalent`. Run
them with:

```
cargo test -p ariadne-pnr --test repair --test repair_equivalence -- --nocapture
```

#### Pre-route slew estimate

`RepairOptions::slew` (off by default) makes the pass estimate the 10 %–90 %
transition at every pin from the placement, and upsize or split by it. It is
a **pre-route estimate**, not a timing analysis. With it off, or `"slew":
null` in a request, the DEF and report are the same as without it.

| `slew` member | unit and range | source |
|---|---|---|
| `wire_resistance_ohm_per_dbu` | Ω/DBU, finite, ≥ 0 | technology resistance per length, over the DEF units |
| `cell_drivers[]`: `cell`, `intrinsic_slew_ps`, `slew_ps_per_ff` | ps and ps/fF, finite, ≥ 0 | a line through the cell's Liberty output transition table (repeaters included) |
| `port_drivers[]`: `pin`, `intrinsic_slew_ps`, `slew_ps_per_ff` | as above | what drives the port from outside |
| `max_transition_ps` | ps, finite, > 0 | default limit, and the limit of every port |
| `cell_max_transition_ps[]`: `cell`, `limit_ps` | ps, finite, > 0 | limit of every pin of a cell, in place of the default |

A pin's limit is the smaller of its configured limit and the `limit` of a
guidance `max_transition` violation naming it. The driver's transition is
`intrinsic_slew_ps + slew_ps_per_ff × C` over the net's whole capacitance `C`;
a sink's is `sqrt(S_driver² + (ln 9 × T_elmore)²)`, the Elmore delay taken
over the Steiner tree with each edge a π segment. Driving pins are checked
against their limits too. A net with no applicable limit, or without the data
to evaluate it, is `unverified`. The formulas, their references and the
editing rules are in the `ariadne_pnr::repair` module documentation. Each
reported net's `slew` gains `worst_ps` and `critical` (`pin`, `slew_ps`,
`limit_ps`: the pin with least slack).

To rerun timing on the edited design, write its netlist, extract or estimate
its parasitics at the corner the parameters came from, and run an STA tool.
`tests/repair_slew_sta.rs` does this for the long-wire fixture with OpenSTA
inside OpenROAD `26Q3-1510-g6cb3f2b704`, before and after, on a SPEF written
from the placement's Steiner trees: the sinks `s3/A` to `s8/A` go from
485–592 ps to 31–149 ps against a 200 ps limit. It selects the `arnoldi`
delay calculator, because the default `dmp_ceff_elmore` was observed to pass
the driver's transition to those sinks unchanged. The fixture's library and
parasitics are artificial, so this is no accuracy claim for any process.

```
cargo test -p ariadne-pnr --test repair_slew --test repair_slew_sta -- --nocapture
```

### Hold repair

`ariadne_pnr::repair::hold::repair_hold` inserts non-inverting delay cells in
front of the data endpoints whose hold slack is below a margin. It is a pass of
its own, with its own documents: a request with the margins and the delay cells,
each with the least and the most delay it adds, and the worst hold and setup
slack of the timing endpoints from an STA run. A chain of up to
`max_cells_per_endpoint` equal cells goes between the net and the endpoint pin,
so the other loads of the net keep their direct connection and the endpoint's
own setup slack bounds the paths it delays. The least delay must bring the hold
slack to its margin and the most delay must leave the setup margin; an endpoint
without such a chain, or without a setup slack, keeps its connections.

No existing component moves. The legalizer places the new cells on free sites
with the rest of the design held, and `legalize::verify` checks the result. The
report, `ariadne-pnr/hold-repair/1`, lists each inserted instance with its cell,
nets and endpoint, each edited endpoint with its slacks and target in ps, and
each skipped one with its reason. The slacks after the edit are estimates from
the request's delays: time the edited design again to settle them. The module
documentation gives the schemas and the skip reasons.

`tests/repair_hold.rs` runs `ariadne-repair` on a three-register design and
times its DEF before and after with a delay walk of its own. The
[GF180MCU counter](../docs/counter-gf180mcu.md#hold-repair) is the measured run
with OpenSTA.

```
cargo test -p ariadne-pnr --test repair_hold
```

### Clock-tree buffering

`ariadne_pnr::cts::buffer::insert` buffers the clock net of a placed DEF
design: it builds the zero-skew tree of `ariadne_pnr::cts` over the net's
sinks, inserts buffers bottom-up where a load exceeds a limit, places each
buffer on a legal site near its merging point with `legalize::legalize`,
splits the net so that the source and every buffer drive their own stage,
and verifies the result with `legalize::verify`; an error returns no design.
The split includes terminals from every regular net record and from `PINS`.
Instances on routed signal wiring stay where they are, as in
`ariadne_pnr::repair`. Placement checks existing routes and top-level pin
metal for shorts. Every buffer of a returned design holds its limit
after placement: an excess is planned around by reserving it under the
limits, and if it remains the result is an error naming the stage.
Supplies may be wired first: a new buffer's power and ground pins are named
on the design's supply nets, such as those of `ariadne-power`, overriding a
`( * pin )` connection of the other kind, and where no one net is determined
the result is an error.
It takes the wire's resistance and capacitance per DBU, the capacitance of
every sink pin by `(cell, pin)`, and the buffer cells that may be inserted,
each with its pins, input capacitance, drive resistance, intrinsic delay and
largest load. Each LEF buffer master supplies one input, one output and
one electrical model. Capacitance is in fF, resistance in ohms and delay in fs, the
units of the kernel. The delay model counts, below every driver, the wire
and the pin capacitances down to the next buffer inputs, and adds to every
sink below a buffer its intrinsic delay and its drive resistance times its
load; the module documentation states the method, with its sources, the
policies that refuse a net, and the report schema `ariadne-pnr/cts/1`, whose
lists are bounded and byte-identical across runs.

The tree is measured three times and the report names the phase of every
figure: *designed*, before legalization, when the balance of the kernel
holds; *legalized*, the designed wire with every pin where the final
placement puts it, each edge lengthened to the distance between its final
ends; and *rebalanced*, the embedding run again from the final pin
positions, the faster side of each merge taking detour wire. With
positive wire resistance, the designed and rebalanced skew is zero within
`cts::buffer::SKEW_BOUND`, relative to the largest arrival. If wire delay
cannot equalize two branches, the pass returns `CtsError::Unbalanceable`.
A measured skew above the bound returns `BufferError::SkewExceeded`.

On a real PDK, [`docs/cts-serv-sky130.md`](../docs/cts-serv-sky130.md) records
this pass and OpenROAD's clock tree synthesis on the placed SERV design with
SKY130 clock buffers, both timed by OpenSTA before routing, and the load limits
at which the pass refuses that design.

`tests/fixtures/cts` is a placed design written for this pass: a clock
driver, sixteen flip-flop-like sinks in two rows, eight unrelated data nets
and wildcard supply nets, on an original cell library of two clock buffers,
two sinks, a driver and a filler. With a wire of 1 ohm and 1e-4 fF per DBU,
clock pins of 2 fF and two buffer cells (1 fF input, 1 ohm, 10 fs and a 6 fF
limit; 2 fF, 0.5 ohm, 8 fs and 20 fF), the pass inserts five buffers, all
the larger cell since every merge loads it with more than 6 fF: the source
drives one, that buffer drives four, and each of those drives four sinks
through junctions. Two of them target sites that fixed fillers hold and
legalization moves them by 1,000 DBU, so the designed wire, 99,500 DBU long
with a latency of 121,638.7 fs and no skew, reads 8,425 fs of skew once
legalized; the rebalanced wire is 106,500 DBU long with a latency of
132,463.9 fs and no skew within the bound. The largest load is 11.5 fF on
the buffer at the top merge, under its 20 fF limit. `tests/cts_fixture.rs`
reads the written DEF back, finds it legal, walks the tree from the source
through the buffers to every sink exactly once, checks the unrelated nets
unchanged, and recomputes every stage load and sink arrival from the final
placement by the documented model. OpenROAD `26Q3-1510-g6cb3f2b704` reads
the fixture LEFs and the written DEF through `tests/openroad-import.tcl`,
copied into a temporary tree with them in place of the recipe's default
inputs, with no warning or error line: `Created 15 nets and 48 connections.`,
`Created 2 special nets and 52 connections.` and `ARIADNE IMPORT OK
regular_nets=15 special_nets=2 connections=111`, the connection count of
every net as the tree has it, the wildcard supply nets reaching the five
new instances. `tests/cts_buffer.rs` runs the pass on smaller designs built
from the same library: a four-sink case whose three buffers and path delays
are summed by hand, a sixteen-sink case of unequal loads, every refusal with
its typed error, identical DEF and JSON from identical requests, and a
600-sink tree whose report truncates its lists while its summary covers the
whole tree. Run them with:

```
cargo test -p ariadne-pnr --test cts_buffer --test cts_fixture -- --nocapture
```

### Placement keep-outs

A `PLACEMENT` blockage and the `HALO` of a `FIXED` or `COVER` component
are keep-outs: `legalize::site_intervals` leaves out every site a keep-out
shares area with, `legalize::legalize` therefore never places a cell in
one, `legalize::verify` reports a `KeepOut` violation for a placed cell
that is in one, and `place` builds its density on the sites that remain,
so a cell that starts inside an exclusion is moved out. A keep-out takes a
site it only partly covers, a footprint that merely touches one is legal,
a halo may reach over another fixed footprint, and a soft blockage or
halo is enforced like a hard one, its flag kept for the reports. The
margins of a `HALO` are the macro's own and follow the component's
orientation; `openroad_agrees_on_the_halo_of_every_orientation` in
`tests/legalize.rs` checks all eight against OpenROAD's transformed halo
as a black-box oracle (skipped without an `openroad` on `PATH`).
`+ PUSHDOWN`, `+ COMPONENT` on a placement blockage and a `HALO` on a
movable component are refused by every placement entry point with a typed
error. `legalize::keep_outs` lists the keep-out rectangles with the free
row-site area they remove, by kind, and the placed cells they hit; the
metrics report repeats this as its `keep_outs` object (schema
`ariadne-pnr/metrics/4`), and `empty_sites` excludes keep-out sites
instead of being `null` for a design with a blockage.

A `PLACEMENT + PARTIAL maxDensity` blockage is no keep-out but a cap on
the movable area inside each of its `RECT` rectangles: `maxDensity`
percent of the area the rectangle shares with the free row sites (sites
under a fixed footprint, a keep-out or outside the die do not count), per
rectangle, rounded down to whole square DBU. A placed cell is charged the
area its footprint shares with the rectangle, so one that straddles the
boundary counts for its part inside only, and overlapping rectangles are
each charged the same cell and checked one against the other.
`legalize::partial_occupancy` lists every rectangle with its usable
area, its capacity and the area the placed cells fill, and
`legalize::verify` reports a `PartialDensity` violation for every placed
cell inside a rectangle over its cap. The legalizer charges each trial's
final on-site footprint intersections, including those of cells shifted
by a cluster merge. If assignment exceeds a cap, it reports
`LegalizeError::PartialCapacity` with the blockage, the required area
inside it and its capacity. A rectangle of 100 percent leaves placement
unchanged, and one of 0 percent permits zero overlap. Each density bin
loses capacity over the portions covered by caps, using the strictest
cap where rectangles overlap and excluding fixed coverage. The solver
uses the same reduction to compute fixed charge and filler area. It
raises the requested target only when the modeled capacity at that
target falls short. The feasibility check compares cells’ demand with
the sites their region, site type and row orientations admit. A site whose
overlap alone exceeds a rectangle’s entire budget separates placement
runs. Overlapping exclusions therefore remove that site once. Other cap
boundaries can lie inside a legal cell footprint.
`tests/legalize.rs` hand-counts a four-site rectangle at 50 percent on a
row, with a straddling footprint, a rectangle off the site grid,
overlapping and repeated rectangles beside a hard exclusion and a cap
that cannot be met, `tests/density.rs` hand-counts the bin capacity a
capped rectangle takes across a bin edge, and `tests/global_place.rs`
places the smallest benchmark under a cap on the right of the die and
holds a design without one to its former placement, byte for byte.

The keep-out fixtures: `tests/legalize.rs` hand-counts a design with
overlapping halos, overlapping blockages and an exclusion that clips a
row, `tests/global_place.rs` places the smallest benchmark under a hard
and a soft blockage and two halos, and `tests/metrics.rs` checks the
`keep_outs` object on a hand-counted design. Run them with:

```
cargo test -p ariadne-pnr --test legalize --test density --test global_place --test metrics
```

## Floorplanner

`ariadne_pnr::floorplan::floorplan` places the hard macros of a DEF design
and fences its soft modules before any standard cell is placed, from an
`ariadne-pnr/floorplan-request/1` document; the module documentation gives
the model, the objective, the search and the error classes. The result is
the input design with each named macro `FIXED` at a chosen location and
orientation, a hard `+ HALO` where the request asks for one, and one
rectangular `+ TYPE FENCE` region per soft module with the `GROUPS` entry
that binds its members to it; every other record is kept, so the result is
what `place` and `legalize` take. `ariadne-floorplan` is the command:

```
cargo run -p ariadne-pnr --bin ariadne-floorplan -- \
    --lef tests/fixtures/floorplan/technology.lef \
    --def tests/fixtures/floorplan/design.def \
    --request tests/fixtures/floorplan/request.json \
    --def-out floorplan.def --output floorplan.json
```

The request names the core, a rectangle of the site/row grid of the
design's rows, the hard blocks with their allowed orientations, optional
asymmetric `halo` margins and per-axis `strap` pitch and phase, and the
soft modules with their `members`, a target `density`, the finite `shapes`
to choose from in sites and rows, optional `min_sites` and `min_rows`, and
an optional declared `area` that must equal the members' cell area. The
`weights` scale the three terms of the objective and the `budget` bounds
the candidate evaluations; `seed` is only used by the heuristic search.

A fence counts contiguous free runs wide enough for at least one member
allowed in that row orientation. Members that can use only a subset of the
row orientations must fit their combined capacity. A hard macro keeps its
input DEF halo when the request omits one. When both specify margins, the
output has a hard halo with the larger margin on each side in macro coordinates.

The report is the `ariadne-pnr/floorplan/1` schema: the `search` that ran
and whether it is `optimal`; the `objective`; each block's `orientation`
or `shape`, `location`, `footprint`, `halo` and, for a fence, the
`available_sites` its rows actually offer against the `required_sites` its
members need at the density; the `envelope` of the footprints with the
blocks that attain each limit; the `metrics`, where `packing_efficiency`
is the block area over the envelope area and `dead_space_fraction` is the
core area less the block area over the core area; and the `hpwl`, in half
DEF DBU since a pin center may lie on a half DBU, with the inter-block and
block-to-IO totals and the heaviest nets. The `blocks` and `hpwl.items`
lists and the four envelope contributor lists are bounded, and each
reports what it omits. A failure is JSON of the same schema with an
`error` whose `class` is `input`, `infeasible` or `budget_exhausted`, and
no DEF is written.

The fixture under `tests/fixtures/floorplan` has a core of 60 by 12 sites
at a nonzero grid origin, three macros of two non-square sizes, an
asymmetric halo, a strap on each axis, two modules with three shapes each,
a shortened row and a missing row. `tests/floorplan.rs` checks it against
the grid, the straps and the keep-outs; enumerates two tiny fixtures
independently and holds the search to their optimum, including a pin case
where scoring the macro centre would choose another orientation; checks
that a fence over a missing row counts the sites that exist; checks every
error class; runs the command's DEF through `def::validate`, `place` and
`verify`; and holds the command's DEF and report to the committed
`expected.def` and `expected.json` byte for byte on both CI runners. Run
it with:

```
cargo test -p ariadne-pnr --test floorplan
```

## Floorplan from a netlist

`ariadne-init-floorplan` writes the DEF the other commands start from: die
area, rows, tracks, unplaced components, top-level pins and nets. It takes a
mapped, flat Verilog netlist, LEF, a top name, a site, and either a target
utilization or explicit boxes in microns.

```sh
cargo run -p ariadne-pnr --bin ariadne-init-floorplan -- \
  --lef ariadne-pnr/tests/fixtures/init_floorplan/technology.lef \
  --lef ariadne-pnr/tests/fixtures/init_floorplan/cells.lef \
  --netlist ariadne-pnr/tests/fixtures/init_floorplan/counter_mapped.v \
  --top counter --site unithd --utilization 40 --core-margin 5 \
  --def-out floorplan.def --output floorplan.json
```

Use `--die X0 Y0 X1 Y1 --core X0 Y0 X1 Y1` instead of `--utilization`,
`--aspect-ratio` (height over width) and `--core-margin` to give the boxes.
`--tracks FILE` reads a platform track grid, one `LAYER X|Y OFFSET PITCH`
record per line, in microns. Layers and axes omitted from the file use the
LEF grid. The GF180 counter uses the seven-track library's `tracks.info`.

The `ariadne_pnr::init_floorplan` module documents the Verilog subset, row
snapping, the track rule and the typed errors. The netlist reader is the
engine's own; `ariadne-check` reads netlists through Yosys and shares no code
with it. Well taps and supply wiring are added afterwards by `ariadne-tap` and
`ariadne-power`; no `GCELLGRID` is written.

On the SKY130 counter of [`docs/sky130-block.md`](../docs/sky130-block.md)
at 40 % utilization, aspect ratio 1 and a 5 um margin, the die, the 11 rows,
the 12 `TRACKS` statements, the 50 components, 21 pins and 62 nets equal
those of `klt place-and-route` to `floorplan` (klt 0.10.15.dev615, OpenROAD
26Q3-1510). The reference also has placed pins, which `ariadne-place-pins`
adds here. With a die away from the origin the two differ: this command
counts track offsets from the design origin, and that OpenROAD build from the
die's lower left corner. For a layer without `OFFSET` this command uses half
the pitch, and that build a whole pitch from the die corner.

The test of the same comparison, and of `ariadne-check`'s `def_netlist_agree`
on the placed counter, needs the installed PDK and Yosys and is skipped
without them:

```sh
P=$PDK_ROOT/sky130A/libs.ref/sky130_fd_sc_hd
ARIADNE_LEF_TECHNOLOGY=$P/techlef/sky130_fd_sc_hd__nom.tlef \
ARIADNE_LEF_CELLS=$P/lef/sky130_fd_sc_hd.lef \
ARIADNE_LIBERTY_CELLS=$P/lib/sky130_fd_sc_hd__tt_025C_1v80.lib \
  cargo test -p ariadne-pnr --test init_floorplan
```

## Power grid

`ariadne-power` adds supply wiring to a floorplanned or placed DEF before
signal routing: a rail along every row edge, straight straps across the die,
and LEF vias where they cross, written as `SPECIALNETS` of one `POWER` and one
`GROUND` net that bind every component supply pin and existing supply port.
A supply net with straps and no top-level pin gets a pin named after the net
that spans its strap on the uppermost layer at the least coordinate. An
existing supply pin is kept under its original name. When the stage needs
to create a pin, another net's pin with the same name causes an error.

```sh
cargo run -p ariadne-pnr --bin ariadne-power -- \
  --lef ariadne-pnr/tests/fixtures/sky130_like/technology.lef \
  --lef ariadne-pnr/tests/fixtures/routed/macros.lef \
  --def ariadne-pnr/tests/fixtures/power/design.def \
  --request ariadne-pnr/tests/fixtures/power/request.json \
  --def-out powered.def
```

The request, `ariadne-pnr/power-request/1`, gives the supply names and uses,
the rail layer and width, each strap's net, layer, width, pitch and offset,
and the vias. Lengths are integers in DEF database units. A strap's `offset`
runs from the lower left corner of the bounding box of the rows to the centre
line of the first strap, and `pitch` from one centre line to the next. The
report, `ariadne-pnr/power-report/1`, counts the wiring per net and lists the
pins whose contact was not verified, such as those of unplaced cells.

A grid that would be cut by a blockage or a macro, that leaves a rail or strap
unconnected, or that misses a placed supply pin is a named error and no DEF is
written. The grid checks routing-layer `SPACING d RANGE lo hi` rules for
rails, straps, via pads and minimum-area patches. The rules, including how
existing supply records are handled and what is not checked (other routing
spacing, voltage drop, electromigration, well ties, feeding
a macro whose pins no rail abuts), are in the `ariadne_pnr::power` module
documentation.

A layer a via stack only passes through gets one more wire where its pads
cover less than the layer's minimum `AREA`; where no such wire is legal, the
run is a named error.

## Pin placement

`place::pins::place_pins`, and the `ariadne-place-pins` command over it,
give every unplaced top-level signal pin a track on the die edge, ahead of
global placement, which needs every pin a net names to have a position. The
caller names the horizontal routing layers, for the left and right edges, and
the vertical ones, for the bottom and top edges:

```
cargo run -p ariadne-pnr --bin ariadne-place-pins -- \
    --lef tests/fixtures/pins/technology.lef --lef tests/fixtures/pins/macros.lef \
    --def tests/fixtures/pins/design.def \
    --def-out pinned.def --hor-layer Across --ver-layer Up
```

Supply pins, `SPECIAL` pins and placed pins are left as they are. A new pin
uses the layer's `WIDTH` across its track, rounded up to the manufacturing
grid. By default the pin starts square and extends into the die by the fewest
grid steps needed to meet the layer's minimum `AREA`. An explicit `--depth`
rounds up to the grid. The resulting depth must be at least the rounded width,
give enough area and fit inside the die. Pin placement uses `WIDTH`
independently of `MINWIDTH`.

The full rectangle clears other pins, placed macro metal, routing blockages
and existing wiring by `SPACING` or `SPACINGTABLE`, and stays out of hard
placement blockages. Metal near the edge can still leave a legal pin the
router cannot reach.
The die must be a rectangle, the LEF and DEF must state the same database
units, and each named layer needs `TRACKS` in the DEF.

Pins whose nets have located endpoints (placed cells or pins) are assigned at
minimum total half-perimeter wirelength, which is the optimum over the slots
when no net holds more than one pin to assign. Pins of nets that share
several are then moved or swapped while that shortens the total, a local
optimum. Endpoints on unplaced cells are left out, and pins with nothing
located are spread evenly over the free slots. The
`ariadne_pnr::place::pins` module documentation states the rules in full.
The report is `ariadne-pnr/pin-place/1`; too few slots is a typed error with
both counts, and nothing is written. The command follows the conventions of
the [stage commands](#stage-commands). Test with:

```
cargo test -p ariadne-pnr --test pin_place
```

On the 21 ports of the counter block ([`docs/sky130-block.md`](../docs/sky130-block.md)),
measured on one component placement (this engine's, made with OpenROAD's
pins in place), the total HPWL of the 21 port nets is 498.85 um with the pins
of OpenROAD 26Q3-1510-g6cb3f2b704 `place_pins -hor_layers met3 -ver_layers
met2` and 460.91 um with this stage's on the same layers; over all nets it is
750.38 um and 712.45 um. This is one small design, recorded on 2026-12-28 on
an 8-vCPU AWS dispatch worker, and is not a claim beyond it. To reproduce, run
`scripts/checker/run.py engine counter` as that document describes, run
`ariadne-place` on its `floorplan.def`, remove the port shapes and placements
from the result, run `ariadne-place-pins`, and evaluate both DEFs with
`metrics::evaluate` over the technology and cell LEFs.

## Route GDSII

`ariadne-gds` draws the wiring and vias of a routed DEF, the `+ ROUTED`,
`+ FIXED` and `+ COVER` records of regular and special nets, as a GDSII stream
for an external layout DRC. It is `gds::route_geometry` followed by
`Stream::gdsii`: pins, cell abstracts and blockages are not drawn.

```
cargo run -p ariadne-pnr --bin ariadne-gds -- \
    --lef tests/fixtures/sky130_like/technology.lef --lef tests/fixtures/routed/macros.lef \
    --def routed.def --layer-map tests/fixtures/routed/layer_map.json \
    --gds routed.gds --output gds.json
```

| Flag | Meaning |
| --- | --- |
| `--lef FILE` | required, repeatable: the technology LEF first, then the cell LEFs |
| `--def FILE` | required: the DEF design |
| `--layer-map FILE` | required: the layer map |
| `--gds FILE`, `--out-gds FILE` | required: the GDSII output |
| `--output FILE` | the report file; standard output without it |
| `--help`, `-h` | print usage on standard error and exit 2 |

The layer map is an `ariadne-pnr/layer-map/1` document, a bare JSON object of
LEF layer names to `[layer, datatype]` pairs, cut layers included:

```
{ "Lok": [1, 0], "Kontakt": [2, 0], "S1": [3, 0], "Cut1": [4, 0], "S2": [5, 0] }
```

A layer is from 0 to 1022 and a datatype from 0 to 255. Every layer the wiring
draws must be there. A LEF name may appear once, and the command also refuses
two names on one GDS pair, which the library's `LayerMap` accepts.

The `ariadne-pnr/gds/1` report has these fields:

| Field | Meaning |
| --- | --- |
| `schema` | `ariadne-pnr/gds/1` |
| `gdsii_bytes` | length of the GDSII file |
| `gdsii_sha256` | its SHA-256, lowercase hexadecimal |
| `rectangles` | rectangles in the whole stream |
| `vias` | DEF via placements on regular and special route points, each counted once |
| `layer_limit` | the most rows `layers` lists, 256 |
| `layers_truncated` | whether more populated pairs exist than `layers` lists |
| `layers` | `{layer, datatype, rectangles}` of each populated GDS pair, ascending |

Exit status is 0 for a written stream, 1 for an input that does not read or
geometry that is refused, 2 for a usage error (including one file named as both
outputs, or as `--gds` with standard output redirected to it) and 3 for an output that could not be written. A failure prints
`ariadne-gds: <category>: <reason>` on standard error, with category `usage`,
`lef`, `def`, `layer_map`, `unmapped_layer`, `unsupported_geometry`,
`inexact_geometry` (an edge on half a database unit) or `output`. Outputs are
published as the [stage commands](#stage-commands) publish theirs, and two runs
on one input give byte-identical files.

## Density fill

`ariadne-density-fill` adds unconnected dummy rectangles to the merged GDSII
layout of a design, cells included, until each selected layer reaches a target
density. It is `density_fill::fill`. The request, the
`ariadne-pnr/density-fill/1` report and the GF180MCU settings are in
[`docs/density-fill.md`](../docs/density-fill.md).

## Stage commands

`ariadne-place`, `ariadne-repair`, `ariadne-cts` and `ariadne-route` run
placement, electrical repair, clock-tree
buffering and routing from files, so a design goes through the flow from a
script. Each takes a technology LEF beside one or more separate cell LEFs
(`--lef` repeats; the first file is the technology and the others are read
with `lef::load_cells`), reads the DEF with `def::validate`, writes the DEF
of its stage to `--def-out`, and writes the stage's JSON report to
`--output` or, without one, to standard output. A run writes all of its
files or none: the texts go first to new temporary files beside their paths,
and a file already at a path is kept aside until the whole set, including a
report on standard output, is written. A failure puts the earlier files
back and leaves no file of the run; a run that is killed while publishing is
not rolled back, and text a failing standard output already accepted cannot
be taken back. An output path must be absent or a regular file (a directory,
FIFO, device or symbolic link is refused). All requested output paths must
be distinct, including hard links to the same file on Unix, and without
`--output` none may be the file standard output is redirected to. A file
that replaces another keeps its permission bits and group (access control
lists and ownership are not carried over). While a run publishes, it holds an
advisory lock beside each output path, and a second run that would write one
of those paths exits 3 without changing it; names ending in `.ariadne-tmp` or
`.ariadne-lock` are reserved for these files and refused as outputs. A stage that refuses the design prints
the library's typed error on standard error and exits 1; an input that does
not read does the same, naming its path; a usage error exits 2; an output
that could not be written exits 3. Two runs on one input give byte-identical
files. `tests/commands.rs` runs each
command on a committed fixture and holds its DEF and report to the library
call on the same inputs byte for byte, checks the flow from file to file
through `place` then `cts` and through `place`, `repair`, `cts` and `route`,
and exercises every exit status. Run it with:

```
cargo test -p ariadne-pnr --test commands
```

**Placement.** The options are `GlobalPlaceOptions` under flags of their
names (`--seed`, `--target-density`, `--overflow-threshold`,
`--max-iterations`, `--max-records`, `--periphery-bias`,
`--cohesion-weight`, `--guide-weight`, `--critical-net-weight`) and
`--guidance FILE` reads an `ariadne-pnr/chronos-guidance/1` document. The
`ariadne-pnr/global-place/3` report includes convergence telemetry,
legalization displacement and operation counts, and the result of verifying
the legalized design. Use `--global-def-out` for the pre-legalization
positions rounded to DEF units, suitable for `ariadne-metrics --reference`.

```
cargo run -p ariadne-pnr --bin ariadne-place -- \
    --lef tests/fixtures/cts/technology.lef --lef tests/fixtures/cts/macros.lef \
    --def tests/fixtures/cts/design.def \
    --def-out placed.def --global-def-out global.def --output place.json --seed 7
```

**Electrical repair.** `ariadne-repair` runs `repair::repair` on a placed DEF,
before routing, since repair never edits a routed net. `--request` is an
`ariadne-pnr/repair-request/1` document, the file form of `RepairOptions` that
`RepairOptions::parse_json` reads: `wire_capacitance_ff_per_dbu`;
`pin_capacitance_ff`, an array of `{ cell, pin, capacitance_ff }`;
`port_capacitance_ff`, an array of `{ pin, capacitance_ff }`;
`max_capacitance_ff`, an array of `{ cell, capacitance_ff }`; and
`max_wire_length_dbu` and `max_fanout`; and `slew`, the
[pre-route slew estimate](#pre-route-slew-estimate). The three arrays, two
limits and `slew` may be absent or `null`. A load with no declared capacitance is not an error: its net
is reported `unverified`, as by the library. An unknown key, a key, pin or cell
named twice, a wrong type, a non-finite number or a missing required member
exits 1, as does a number out of range. `--guidance` is the Chronos timing
guidance of the [repair](#electrical-repair) section; it is required. The
report is `ariadne-pnr/repair/1`, and exit status 0 means the pass ran: read the
report for what is left unrepaired.

```
cargo run -p ariadne-pnr --bin ariadne-repair -- \
    --lef tests/fixtures/sky130_like/technology.lef --lef tests/fixtures/routed/macros.lef \
    --def tests/fixtures/flow/design.def \
    --request tests/fixtures/flow/repair.json --guidance tests/fixtures/flow/guidance.json \
    --def-out repaired.def --output repair.json
```

**Hold repair.** With `--hold-request` and `--hold-timing` in place of
`--request` and `--guidance`, `ariadne-repair` runs the
[hold pass](#hold-repair) alone. The documents are
`ariadne-pnr/hold-repair-request/1` and `ariadne-pnr/hold-timing/1`. When no
endpoint is edited, `--def-out` is a byte-for-byte copy of `--def`. Run it before
routing and before filler cells take the free sites.

```
ariadne-repair --lef tech.lef --lef cells.lef --def cts.def \
    --hold-request hold-request.json --hold-timing hold-timing.json \
    --def-out hold.def --output hold.json
```

**Clock-tree buffering.** The request is an `ariadne-pnr/cts-request/1`
document, the file form of `cts::buffer::Request` that `Request::parse_json`
reads. It states every field: the clock `net`; the `wire` parasitics per DBU,
`resistance_ohm_per_dbu` and `capacitance_ff_per_dbu`; the `buffers` that may
be inserted, each with its LEF `cell`, `input` and `output` pins,
`input_capacitance_ff`, `drive_resistance_ohm`, `intrinsic_delay_fs` and
`max_load_ff`; the sink capacitances `pin_capacitance_ff`, an array of
`{ cell, pin, capacitance_ff }`; and the top-level sink capacitances
`port_capacitance_ff`, an array of `{ pin, capacitance_ff }`. The two arrays
may be absent or `null` when the net needs neither. An unknown key, a key or
a pin named twice, a wrong type, a non-finite number or a missing field is a
`RequestError`; whether the values are in range, and whether the design and
the LEF state what the request names, is for `cts::buffer::insert` to judge.
`tests/fixtures/cts/request.json` states the request of the fixture section
above, with the `clk` port's capacitance as well, which that tree does not
read and which changes nothing; the report is `ariadne-pnr/cts/1`.

An optional `max_transition_ps` also bounds the modeled 10–90 % transition at
every clock sink and buffer input, before routing. It needs
`intrinsic_slew_ps` and `slew_ps_per_ff` on each buffer cell that may be
inserted, and takes the same pair as `source_driver` to judge the source's own
stage; without it the report says that stage is unmodeled. The report then
adds `summary.transition` with the worst modeled transition of each phase.
The estimate, how a tree is planned under it and its errors are in the
`cts::buffer` module documentation. Without the limit the DEF and the report
are unchanged.

```
cargo run -p ariadne-pnr --bin ariadne-cts -- \
    --lef tests/fixtures/cts/technology.lef --lef tests/fixtures/cts/macros.lef \
    --def placed.def --request tests/fixtures/cts/request.json \
    --def-out buffered.def --output cts.json
```

**Routing.** `--via-cost` and `--max-iterations` set the `Options` of
`route::flow`, and the report is `ariadne-pnr/route/1`. On
`tests/fixtures/routed/tight.def` the command exits 1 with the
`NotConverged` error of the routing section and writes nothing.

```
cargo run -p ariadne-pnr --bin ariadne-route -- \
    --lef tests/fixtures/sky130_like/technology.lef --lef tests/fixtures/routed/macros.lef \
    --def tests/fixtures/routed/design.def \
    --def-out routed.def --output route.json
```

**Well-tap insertion.** `ariadne-tap` takes a floorplanned DEF, a
`CLASS CORE WELLTAP` macro and a maximum distance in DEF database units,
and writes the DEF with taps appended to `COMPONENTS` as `+ SOURCE DIST + FIXED` entries
(`legalize::tap`). Existing components and nets do not change. Run it before
placement: placement, clock-tree buffering and filler insertion keep `FIXED`
components where they are, and `ariadne-power` connects the taps' supply pins.
The distance is an input; no process value is built in.

```
cargo run -p ariadne-pnr --bin ariadne-tap -- \
    --lef tech.lef --lef cells.lef --def floorplan.def \
    --tap TAPCELL --max-distance DBU \
    --def-out tapped.def --output tap.json
```

The distance is defined as follows:

- It is measured **along the row**. Only taps of the same `ROW` count, not
  those of a row above, below or abutting.
- It runs to the tap's **farther edge**, since LEF does not say where in the
  cell the well contact is.
- Coverage extends across the whole declared `ROW`, including points under
  fixed components, blockages and halos. Each `ROW` fragment in a cut
  floorplan gets its own coverage.

A new tap fits on the row's site grid inside the die. It takes the row's
orientation or its y mirror where the site and macro allow it. It overlaps no
`FIXED` or `COVER` component, stays out of hard and `SOFT` placement
blockages and halos, and does not straddle a `FENCE` boundary. Its name
must resolve to a compatible region under any matching `GROUPS` membership.
`PARTIAL` blockages constrain movable cells, which can be placed later
around the fixed taps. Each row gets the fewest new taps that cover it. An
existing fixed or cover instance of the tap macro counts if it fits on the
grid inside the die and has a legal orientation. A second run adds no taps.
If any row cannot be covered, the command names the row, exits 1 and writes
nothing.

The report is `ariadne-pnr/tap/1`: `macro`, `max_distance`, `taps`,
`existing_taps`, `row_count` and the first 256 `rows` (name, one coverage
segment per row, taps added). `tests/tap.rs` checks coverage independently,
compares tap counts with an exhaustive search on small rows and runs
OpenROAD's `check_placement` on a tapped design where OpenROAD is installed.

```
cargo test -p ariadne-pnr --test tap
```

**Filler insertion.** `ariadne-fill` takes a placed DEF and one `--filler
MACRO` per filler cell, and writes the DEF with the empty row sites filled by
`legalize::fill`. The fillers are appended to `COMPONENTS` as
`+ SOURCE DIST + PLACED`; no existing record changes, except that a supply net
may gain `( filler pin )` connections. A filler macro must be known, have no
pin but `USE POWER` and `USE GROUND` ones, and be one site high and a whole
number of sites wide on the site of some row, else the command exits 1 and
writes nothing. So does a placement that does not pass `legalize::verify`.

```
cargo run -p ariadne-pnr --bin ariadne-fill -- \
    --lef tech.lef --lef cells.lef --def placed.def \
    --filler FILL4 --filler FILL2 --filler FILL1 \
    --def-out filled.def --output fill.json
```

Each empty run of sites gets the combination of the widths that covers the
most sites, with the fewest cells at that coverage. Widths 4, 3 and 1 fill
a run of 6 with 3 and 3. No filler meets
a component, a hard or soft placement blockage or a halo, and the result
passes `legalize::verify`:

- Fillers inside a `FENCE` get its `+ REGION`. Sites partly covered by a
  fence, shared by fences, or inside a later fence with the same name stay
  empty. A group can claim a filler name for an inclusive region when that
  region contains the entire filler. The tiler considers narrower cells and
  later starts when group membership rules out a footprint. If neither
  prefix offers a compatible name anywhere in an otherwise fillable run,
  the command reports `NameClaimed`.
- **`PARTIAL` blockages keep sites empty.** The stage processes runs in
  increasing `(y, x)` order. It considers later starts and coverings with
  gaps and charges only the chosen filler footprints. A repeat fill adds
  nothing. `capped_sites` counts how many eligible empty sites would still
  be held back if the remaining area budget were assigned in site order.
- A supply pin is covered by a `( * pin )` connection on a net of its use, or
  added to the net of that use that names the pin, or to the only net of that
  use. If a conflicting wildcard cannot be overridden by an unambiguous
  explicit connection, the stage returns `WildcardSupplyConflict` and the
  command writes nothing. A pin without a wildcard or an unambiguous supply
  net is counted in `unbound_supply_pins` and the command still exits 0.
  `NETS` and `SPECIALNETS` records of the same net share its effective use.

The report is `ariadne-pnr/fill/1`: `fillers`, `sites_filled`, `cells` per
macro, `capped_sites`, `empty_sites`, `gap_count`, the first 256 `gaps` (row,
`x`, `y`, width in sites), the exact `unbound_supply_pins` total and the first
256 `unbound` pin details in macro and pin order. `ariadne-check` needs a
Liberty entry for each filler cell when supply nets use wildcards (see
`docs/checker-baselines.md`). `tests/fill.rs` hand-counts the fill of small
designs and, where OpenROAD is installed, runs its `check_placement` on a
filled one:

```
cargo test -p ariadne-pnr --test fill
```

**Netlist export.** `ariadne-verilog` writes the structural Verilog (IEEE
1364-2005) of a DEF design and its LEF library, so a repaired or buffered
design has a netlist again for `ariadne-check`, equivalence checking and timing
analysis. It is `verilog::netlist`; the module documentation of
`ariadne_pnr::verilog` states how names, ports, aliases, bus pins and supplies
are written.

```
cargo run -p ariadne-pnr --bin ariadne-verilog -- \
    --lef tech.lef --lef cells.lef --liberty cells.lib --def filled.def \
    --verilog-out post.v --output verilog.json
```

By default the netlist has no supply connections and no `SOURCE DIST` cell
with supply pins alone; `--include-pg` and `--include-physical` add them. DEF
identifiers are kept character for character, DEF backslash escapes included.
LEF does not order the bits of a cell bus, so a connected bus pin of two or
more bits needs its range from `--liberty` and is refused without it.
The report is `ariadne-pnr/verilog/1`: port, wire, `assign` and instance
counts and at most 256 diagnostics, with `omitted` and `truncated`. A design
it cannot write (an unknown macro or pin, a pin on two nets, two ports or
instances of one name, two `inout` ports on one net) exits 1 and writes nothing. `ariadne-check` needs a
Liberty entry for each physical cell of the DEF, emitted or not.
