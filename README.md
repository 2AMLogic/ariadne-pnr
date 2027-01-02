# ariadne-pnr

A from-scratch, MIT-licensed Rust physical implementation engine — LEF/DEF data model, analytical global placement, legalization, clock-tree synthesis, and detailed routing — exposing deterministic JSON cost and congestion surfaces to AI hardware agents.

**Ariadne takes a mapped Verilog netlist and LEF to a routed DEF.** The
8-bit counter passed all eight `ariadne-check` gates on SKY130 and GF180MCU
after placement, clock-tree synthesis, fill, power-grid generation and signal routing.
[SKY130 counter run](docs/sky130-block.md#powered-and-routed-counter-350) ·
[GF180MCU counter run](docs/counter-gf180mcu.md)

The Rust crate reads and writes LEF
technology and macro abstracts, including pins and obstructions, and DEF
floorplans, placement, connectivity, vias, and routed wiring. It uses exact
database-unit geometry and validates DEF references against the LEF library.
CI enforces the clean-room licence boundary. The metrics library and
`ariadne-metrics` command report HPWL, rectilinear Steiner wirelength
estimates, bin density, movable tightness, empty legal sites, group fill and
net classes, displacement and directional RUDY congestion as bounded,
deterministic JSON. The placement
library also provides a weighted-average wirelength objective and analytical
gradients for continuous cell coordinates. It also provides an Abacus row
legalizer for standard cells and a placement verifier that checks row and die
containment, site alignment, orientation and overlaps. An analytical global
placer (`place::global`) spreads the standard cells around fixed pins and
macros with Nesterov's method, hands the result to the legalizer and records
its convergence as bounded JSON. It can weight nets by criticality from
Chronos timing guidance. A detailed-placement pass (`place::detail`, off by
default) then shortens the wires of the legal placement with local moves. On the SERV floorplan of the checker baseline on
`sky130A`, the placer's result passes OpenROAD `check_placement`, and
[`docs/placement-serv-sky130.md`](docs/placement-serv-sky130.md) records its
HPWL, displacement and run time against an OpenROAD placement of the same
DEF, measured by `ariadne-metrics`.

The floorplanner packs hard macros and fences soft modules. Post-placement
electrical repair can upsize gates or insert repeaters, then legalizes and
verifies the edited placement. A separate hold pass inserts delay cells in
front of endpoints that fail hold. Clock-tree synthesis builds a zero-skew tree
under the Elmore delay model, inserts clock buffers into it bottom-up
against load limits, legalizes them and splits the clock net in the DEF.
The routing library provides global and detailed routing kernels, derives
capacities, tracks and pin access from placed LEF/DEF, and runs a placed
design from coarse GCell routes through their guides to `+ ROUTED` wiring
in the DEF, with a bounded JSON report
([`ariadne-pnr/README.md`](ariadne-pnr/README.md)).

The `ariadne-init-floorplan` command makes the floorplan DEF a flow starts
from, out of a mapped flat Verilog netlist and LEF
([`ariadne-pnr/README.md`](ariadne-pnr/README.md#floorplan-from-a-netlist)).

The `ariadne-power` command writes supply rails, straps and vias into the DEF
as `SPECIALNETS`, ahead of signal routing
([`ariadne-pnr/README.md`](ariadne-pnr/README.md#power-grid)).

The `ariadne-check` command judges a finished place-and-route submission
from any tool against its design inputs: die, ports, macros and sequential
cells unchanged, DEF and netlist in agreement, netlist equivalence by
`klt equiv`, placement legality by OpenROAD, nets routed, power pins
connected and DRC by `klt drc`, each gate `pass`, `fail` or `unverified`
in one deterministic JSON report, with cell area and routed wirelength from
the DEF and LEF and timing, power and electrical limit checks from `klt sta`
on the submission with its SPEF, each metric `measured` with its basis or `unverified` with
the reason ([`docs/checker.md`](docs/checker.md)).

The `ariadne-place-pins`, `ariadne-place`, `ariadne-repair`, `ariadne-cts` and
`ariadne-route` commands run top-level pin placement, placement, electrical
repair, clock-tree buffering and routing from LEF and DEF files, each
writing the DEF of its stage and the stage's JSON report, so a design goes
through the flow from a script
([`ariadne-pnr/README.md`](ariadne-pnr/README.md)). `ariadne-tap` adds well-tap
cells to a floorplan's rows before placement. `ariadne-fill` then fills
the empty row sites of a placed design with filler cells, and `ariadne-verilog`
writes the structural Verilog netlist of the result. `ariadne-gds` streams
routed wiring to GDSII for an external DRC. `ariadne-density-fill` adds
dummy metal and poly to a full layout for its density rules
([`docs/density-fill.md`](docs/density-fill.md)).

## Why build this

With [chronos](https://github.com/2AMLogic/chronos) handling static timing analysis, [pex](https://github.com/2AMLogic/pex) extracting parasitic RC networks, and [klayout-tools](https://github.com/2AMLogic/klayout-tools) running physical DRC/LVS, place-and-route is the remaining opaque C++/Tcl bottleneck in the RTL-to-GDS loop. `ariadne-pnr` builds a clean-room, multi-threaded Rust physical implementation engine whose placement density, RUDY congestion, wirelength, timing slack, and DRC violations are inspectable and steerable as structured JSON at every stage.

## The plan

1. **Licence gate and LEF 5.8 / DEF 5.8 front end.** Lossless technology-LEF, cell-macro-LEF, and floorplan/netlist-DEF parser and writer with round-trip geometric invariants.
2. **Row/site Abacus legalizer and physical metric engine.** Standard-cell row snapping, macro keepout enforcement, HPWL, FLUTE/Steiner wirelength estimates, and RUDY congestion maps in bounded JSON.
3. **Timing- and wirelength-driven analytical global placer.** Smooth log-sum-exp / weighted-average wirelength gradient + spectral/electrostatic density penalty with Nesterov acceleration.
4. **Zero-/bounded-skew clock-tree synthesis (CTS) and gate buffering.** Topology construction (DME / clustering), buffer insertion against Liberty slew/cap limits, and incremental legalization.
5. **Negotiated-congestion global router and track-assigned A* detailed router.** Multi-layer track/via grid graph, DRC-aware pin access and maze routing, verified end-to-end by `klayout-tools` DRC/LVS and `chronos` STA on open PDKs (`sky130`, `gf180mcu`, `ihp-sg13g2`, `asap7`).

## Correctness

Every module is tested against analytical / synthetic cases with known exact
answers and differentially checked against OpenROAD, `klayout-tools` DRC/LVS, and `chronos` / OpenSTA run as external verification oracles — sharing zero
oracle source code.

## Licence

MIT. See [`LICENSE`](LICENSE) and [`CONTRIBUTING.md`](CONTRIBUTING.md).
