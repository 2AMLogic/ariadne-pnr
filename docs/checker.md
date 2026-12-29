# The checker

`ariadne-check` judges a finished place-and-route submission against the
design inputs it came from, whatever tool made the submission. It is the
command, report, gates (#80, #81) and metrics (#82) of #78.

```
cargo run -p ariadne-pnr --bin ariadne-check -- tests/fixtures/check/request.json
```

## Where the code lives

The command is in this repository, as a second binary of the crate, next to
`ariadne-metrics`. It was decided against `klayout-tools` on 2026-12-23
(`klt 0.10.11.dev670+ge2af956e0845`, klayout-tools `main` at `53529fabd`),
and the decision is recorded here and on #80.

- **Nothing there judges a submission.** No `klt` verb takes a design's inputs
  with a finished DEF and netlist. `klt signoff` aggregates evidence envelopes
  and grades them against an evidence-tier checklist, and `klt eval` scores a
  descriptor of `klt` runs. Neither compares a DEF with its floorplan or a
  netlist with its input, and a search of the klayout-tools issues for a
  place-and-route checker, a submission checker and `ariadne` found none open.
  So there is nothing to reuse whole, and nothing here is a second version of.
- **What `klt` and OpenROAD do, the checker runs.** Equivalence is `klt
  equiv` with `engine: "yosys-sequential"`, run as an external program at a
  pinned version; its request and response are used as documented in its own
  `equiv.md`, not redefined. DRC is `klt drc` on the layout the request names,
  gated on the `status` of its report as its `drc.md` documents it. Placement
  legality is OpenROAD's `check_placement`, whose `-report_file_name` JSON
  names every violating instance by category. The checker writes no DRC deck
  and no placement checker of its own.
- **This repository is the consumer.** #78 needs the checker to measure
  `ariadne-pnr` end to end, and the report is a bounded, deterministic JSON
  surface, the contract of every command here. It reads DEF with the crate's
  DEF reader and needs no Python runtime on the host.

## Independence

The checker shares the crate's DEF reader with the engine it will judge. That
is acceptable for these gates, for three reasons.

1. **The reference side is never written by this crate.** The input netlist,
   the reference DEF, the LEF and the Liberty come from synthesis and
   floorplan tools. A reader bug that mirrored a writer bug would therefore
   show as a mismatch against the reference, not as a pass.
2. **The reader refuses what it does not model.** An unknown statement or
   option is a diagnostic, not a skipped record, and every read failure leaves
   its gate `unverified`. A submission in a DEF the reader does not fully
   read is `unverified`, never `pass`.
3. **The netlist is read by Yosys, not here.** Both netlists are elaborated
   by Yosys (`read_liberty -lib`, `hierarchy -check -top`, no optimisation,
   `write_json`), so the DEF and the netlist are always read by two
   independent programs. The crate reads no Verilog at all.

What is not covered: a bug in this DEF reader that affects the reference and
the submission alike, such as a misread coordinate, would pass both. The
[OpenROAD baselines](checker-baselines.md) pass through the same reader, which
is the first check against that risk.

The layout gates are held to this in different degrees.

- **`placement_legal` is independent.** OpenROAD reads the DEF and the LEF
  files from the paths the request names, and the checker never writes a DEF
  of its own for it: the submission is judged as written, never repaired or
  legalised first. A cell off its site, which a repair pass would snap back,
  is reported as `off_site`.
- **`nets_routed` and `power_connected` are the crate's own reader judging
  the submission with no reference side.** They read wiring and net
  membership, and `def_geometry` draws the DEF's wiring with the LEF's
  shapes, all of which a reader bug could misread the same way the engine's
  writer wrote it. Apart from that, `klt components` judges where the
  layout the request names, when the request names a `stack`: the checker
  asks which component each pin's point lies on, and `klt`, not this crate,
  answers from that geometry. The points come from this crate's LEF and DEF
  readers, so a misread placement would be asked about in the wrong place;
  OpenROAD confirms those placement conventions as an oracle in the metrics
  tests. Without a stack these two gates judge the DEF alone.

## Request

`ariadne-check REQUEST [--output FILE]`. The request is an
`ariadne-pnr/check-request/1` document; the schema and the gates are
documented in the `ariadne_pnr::check` module documentation and
`tests/fixtures/check/request.json` is a complete example. Every path is
relative to the request file.

| File | Role in the report |
|---|---|
| `inputs.netlist` | `input_netlist`: the synthesized netlist |
| `inputs.def` | `reference_def`: the floorplan, with die, ports and fixed macros |
| `inputs.lef[]` | `lef`: the technology LEF, then cell LEFs |
| `inputs.liberty[]` | `liberty` |
| `submission.def`, `submission.netlist`, `submission.spef` | `submission_def`, `submission_netlist`, `spef` |
| `submission.gds` | `submission_gds`: the layout `drc_clean` runs on and `klt_components` probes, a GDSII or OASIS stream; optional |
| `drc.deck_file` | `drc_deck`: a PDK's native deck for `--engine klayout`; optional |

Every file is recorded in the report under `inputs` by role, by the path the
request names and by the SHA-256 of its content. `submission.spef` is the
parasitics of the submission, extracted by whatever the request's
`metrics.extractor` names; a SPEF without an extractor is a request error,
since the report must say what produced the parasitics it timed.

The metrics that need a timing run are asked for by `metrics.sta`, and a
request without it leaves them `unverified`:

```json
"tools": { "klt": { "version": "klt 0.10.11" }, "openroad": { "version": "26Q3-1510" } },
"metrics": {
  "extractor": "OpenROAD OpenRCX 26Q3-1510",
  "sta": { "cell_library": "sky130_fd_sc_hd", "corner": "tt_025C_1v80",
           "clock_port": "clk", "clock_period_ns": 10.0,
           "input_delay_ns": 0.0, "output_delay_ns": 0.0,
           "propagated_clock": true, "activity": 0.1, "duty": 0.5 }
}
```

`cell_library`, `corner`, `clock_port` and `clock_period_ns` are required;
they name a library and a corner of an installed PDK, which is how `klt sta`
finds the LEF and the Liberty it times with. The I/O delays constrain the
ports; without them a design whose paths all begin or end at a port is
unconstrained. `propagated_clock` is for a post-CTS DEF: the clock is ideal
otherwise, and hold leaves out the clock tree. `activity` and `duty` are
OpenSTA's global switching activity; without them the power is estimated
under the engine's own default, and the report says so. The `tools.openroad`
pin binds the engine `klt sta` reports, which `klt` runs from `PATH`.

`tools.openroad` names the OpenROAD binary like the other tools, `-version`
answering for it. `drc` names the deck: `deck` is a curated `klt drc` deck
(`sky130`, `gf180mcu`, ...), `deck_file` a native deck for
`--engine klayout`, never both; `top` is the cell to check when the stream
has more than one, and `timeout_s` bounds the run, 300 by default.

`stack` names the layers of `submission.gds`, which turns on the check of
where its wiring reaches. Without it `nets_routed` and `power_connected`
judge the DEF's declaration alone.

```json
"stack": {
  "conductors": [{"name": "M1", "layer": [1, 0]}, {"name": "M2", "layer": [3, 0]}],
  "vias": [{"name": "V1", "layer": [2, 0], "between": ["M1", "M2"]}],
  "wells": ["nwell", "pwell"], "top": "chip", "timeout_s": 300
}
```

`conductors` maps LEF layer names to the GDSII layer and datatype that
draws them; `vias` names, for each via, the layer of its shapes and the two
conductors it joins; `top` is the layout's top cell when it is not named
like the design, and `timeout_s` bounds each `klt components` run. These
are the objects `klt components` documents, and it is given them as they
stand. A name with a comma, an `=` or whitespace in it, a conductor named
twice, a via between conductors that are not named and a layer that is not
two numbers are request errors.

`wells`, optional, names the LEF layers of the wells, on which cells such as
`sky130_fd_sc_hd` draw their `VPB` and `VNB` supply pins. A pin shape is set
aside, with no probe, only when all three hold: the request names its layer
in `wells`, the LEF declares that layer `TYPE MASTERSLICE`, and the LEF
declares the pin `USE POWER` or `USE GROUND`. A signal pin on such a layer,
a supply pin on any other unmapped layer, and a `ROUTING` layer named in
`wells` stay `unverified` as `layer_unmapped`. A pin with shapes on both a
well and a conductor has its conductor shapes probed. Both `klt_components`
checks count `well_pins_set_aside`, the pins with no shape left to probe, and
`well_shapes_set_aside`, every shape skipped; a count of zero is not written.
A name that is both a conductor and a well, or a well named twice, is a
request error. Only component pins are set aside: a top-level pin's port on
a well stays `layer_unmapped`. **A `pass` with wells set aside says nothing
about well ties**: an untied well, or one tied to the wrong net, passes. The
DEF checks are the same with or without `wells`, so a `VPB` or `VNB` pin that
no supply net names still fails as `power_pin_disconnected`.

## Gates

Each gate is `pass`, `fail` or `unverified`, and so is each check it is made
of. The verdict is `fail` when any gate fails, else `unverified` when any is
unverified, else `pass`. It is never `pass` while a gate is not `pass`.

| Gate | Checks | Holds |
|---|---|---|
| `inputs_unchanged` | `die` | The `DIEAREA` equals the reference, compared in a common scale |
| | `ports` | Every port of the input netlist is in the submitted netlist with the same direction and width and in the DEF with the same direction; a pin the reference DEF places is at the same place and orientation. A pin the reference does not place is `unverified`, since a move cannot be judged |
| | `fixed_instances` | Every component the reference DEF holds `FIXED` or `COVER`, which is how a floorplan holds its macros and pads, is in the submission with the same cell, place and orientation |
| | `sequential_cells` | Every instance of a cell with an `ff`, `latch`, `memory`, `statetable`, `ff_bank` or `latch_bank` group is in the submitted netlist with a cell of the same state: the same kind, the same attributes and the same signal pins, and for a bank the same width, its third argument. Another drive strength of the same function passes and is counted as `resized`; a removed instance or another function fails |
| | `blockages` | Every shape of every `BLOCKAGES` entry of the reference DEF is in the submission with the same restriction: the same layer or `PLACEMENT`, the same `SLOTS`, `FILLS`, `SOFT`, `PARTIAL` density, `COMPONENT`, `SPACING`, `DESIGNRULEWIDTH` and `MASK`, at the same place in a common scale. A blockage without `EXCEPTPGNET` covers a reference one that has it, being stricter. `PUSHDOWN`, the order of entries and how shapes are grouped into entries do not count, and a submission may add blockages. One missing fails as `blockage_missing`. Shapes are compared one for one: a submission that cuts the same area into other rectangles fails |
| `def_netlist_agree` | `instances` | Every netlist instance is a DEF component with the same name and cell. A DEF component the netlist does not instantiate fails unless its Liberty cell has no signal pin, that is no `pin`, `bus` or `bundle` group (`physical_only`); a cell the Liberty files do not describe is `unverified` |
| | `connectivity` | Every regular DEF net joins the same endpoints as a netlist net and the other way round. A net declared `USE POWER` or `USE GROUND` that joins no signal pin is instead set aside and counted as `supply_nets_set_aside`. Net names are not compared. A `( * pinName )` connection stands for that pin of every component whose Liberty cell declares it, except a pin a net names outright, in `NETS` or in `SPECIALNETS`; one whose pin no component's cell declares is `unverified` as `wildcard_matches_nothing`, and a component it may stand for whose Liberty cell is not described is `unverified` as `wildcard_cell_unknown`, with no net failed on it |
| `equivalence` | `yosys-sequential` | `klt equiv` proves the submitted netlist equivalent to the input. `equivalent` passes; a `counterexample` that the engine's simulation reproduced fails; a counterexample nobody reproduced, `inconclusive`, a scope error, a timeout or a missing `klt` is `unverified` |
| `placement_legal` | `check_placement` | OpenROAD's `check_placement` on the submitted DEF and LEF files finds nothing: no cell unplaced (`unplaced`), off a site (`off_site`), outside the rows (`outside_rows`), overlapping another (`overlap`, naming both cells) or violating its padding (`padding`). A legal placement counts `instances`. Without OpenROAD, or with a version that differs from its pin, `unverified` |
| `nets_routed` | `wired` | Every signal net with two or more distinct connections across `NETS`, `SPECIALNETS` and top-level `PINS + NET` assignments carries wiring (`+ ROUTED`, `+ FIXED` or `+ COVER`); one without fails as `net_unrouted`. Nets of one connection are counted `single_pin` (a lone `( * pinName )` is not one: unwired, it is `unverified` as `wildcard_unrouted`), a regular net of `USE POWER` or `GROUND` is left to the power gate and counted `supply`, and a routed net counts `routed` |
| | `klt_components` | Only when the request names a `stack`. `klt components` on `submission.gds` is asked which component one point of each shape of every pin's geometry lies on, on the conductor the stack maps the shape's layer to. The pins of every signal net must lie on one component, and no other net's pin on it. A net whose pins lie apart, or lie on no conductor at all, fails as `net_open`, naming up to three pins and the component each lies on beside the one the rest share; a net that shares a component with another fails as `net_short`. A pin that cannot be asked about, because its component is unplaced, its layer is not in the stack or its cell is not described, is `unverified`, as are a missing layout or `klt`, a `klt` of another version than its pin, and a run that fails |
| | `def_geometry` | The DEF's wiring of every signal net, drawn as metal ([below](#the-def-geometry-check)), joins the net's pins and touches no other net. A net whose pins fall into more than one group fails as `net_open`, naming up to three pins outside the largest group; one that meets another net fails as `net_short`, naming up to three nets and where they first meet. A net with a part that cannot be drawn is `unverified` and never `net_open`, though what was drawn can still be shorted. Metal below a routing layer's `AREA` fails as `min_area` ([below](#the-def-geometry-check)) |
| `power_connected` | `pins` | Every pin the LEF declares `USE POWER` or `USE GROUND` is named by a net of that use, in `NETS` or `SPECIALNETS`, either outright or as `( * pinName )`, and so is every such top-level pin. An outright connection takes precedence over a wildcard one. A pin no net names fails as `power_pin_disconnected`; one on a net of another use, or of no declared use, as `power_pin_wrong_use`. Each pin counts `pins` and each matched one `connected` |
| | `klt_components` | The same run: every pin of each supply net must lie on the component the net's other pins lie on. One apart fails as `power_pin_unreached`, naming the pin, and a supply net that shares a component with another net as `power_net_short`. What is `unverified` is as for `nets_routed` |
| | `def_geometry` | The same for the nets of `USE POWER` or `GROUND`, whose shorts fail as `power_net_short`; their metal is held to `AREA` too |
| `antenna_ratios` | `process_antenna` | Every gate of every signal net stays within the LEF's process antenna ratios at every fabrication step ([below](#the-antenna-check)). One beyond a limit fails as `antenna_ratio`. What cannot be evaluated is `unverified` |
| `drc_clean` | `klt_drc` | `klt drc` on `submission.gds` with the request's deck. `status: clean` passes and records the deck's name, content hash, release state, the `klt` and KLayout versions, the rules checked and skipped and the layers in the stream no rule covers; `violations` fails, one `drc_violation` per finding up to `max_findings`, subject the rule, with `violations` counting the deck's own total. `clean_partial` is `coverage_partial`, `coverage_unknown` and `not_checked` are `coverage_unknown`, and a deck that does not run is `tool_failed`: all `unverified`. No deck named is `deck_missing`, no layout `layout_missing`, a layout that cannot be read `input_unreadable`, no `klt` `tool_missing` |

A bus bit is compared by the index its declaration gives it, so a bus that
is not numbered from 0 is neither a fault nor left unverified. Yosys records
`offset` on a port whose range does not start at 0 and `upto` on one that
ascends, and bit `i` of an `n`-bit bus, counting from the least significant,
is then `offset + i`, or `offset + n - 1 - i` when it ascends. So `d[2:1]`
names its two bits `d[1]` and `d[2]`, `d[1:2]` names them `d[2]` and `d[1]`,
and a one-bit port declared `[3:3]` is `d[3]`. The same record on the port
of a cell's module numbers the pins of its instances: a cell with the bus
`A[4:3]` has the pins `A[3]` and `A[4]` on an instance, whether the cell is
a Liberty cell or a Verilog black box. A one-bit port declared `[0:0]` is
`d[0]`, and a `[0:0]` pin of an instance `A[0]`. Yosys writes neither key
for that range and marks it with the `single_bit_vector` attribute on the
net of the port's name, as observed with Yosys 0.67; a Yosys that omits the
attribute would have it read as a scalar. A scalar port is named bare. The
DEF must use these names; one that numbers the same bits from 0 fails
`connectivity`.

A DEF pin name, and the pin of a component in a net, is read with the bus
bit characters its own file declares: a bit written `d<0>` in a DEF whose
`BUSBITCHARS` is `<>` is compared as `d[0]`, in `ports` and in `connectivity`
alike. The reference DEF and the submitted DEF may declare different pairs.
A DEF that omits `BUSBITCHARS` uses `[]`.

A net under `NETS` declared `+ USE POWER` or `+ USE GROUND` is a supply. A
Liberty `pg_pin` is not a signal pin, so Yosys puts none of them in a
netlist and no netlist net joins the supply: such a net is set aside rather
than failed, and `connectivity` counts how many in `supply_nets_set_aside`.
It is set aside only when it joins no signal pin: no endpoint the netlist
connects or ties, and no pin a component's Liberty cell declares as a signal
pin, even one the netlist leaves open. A supply net that joins one is
compared like any other net, so a DEF that ties signal pins to a supply fails
as `net_missing_from_netlist`, or as `supply_net_short` when it repeats the
pins of another DEF net. The same comparison applies to a supply that the
netlist carries, and to every net whose `USE` is not `POWER` or `GROUND`,
whatever its name.

A curated `clean` is not "zero DRC violations" on its own: the curated
sky130 deck of `klt 0.10.11` enforces 156 rules and leaves 346 unenforced
(`klt deck info --deck sky130`). The report's `deck_hash`, `deck_released`
and `layers_without_rules` details say which deck ran and what it did not
look at; the gate passes on what the deck checked, and the deck is the
request's choice.

### The DEF geometry check

`def_geometry` needs the submitted DEF and the LEF files and no external
tool. It draws, in integers of half a database unit:

- **Wires.** Regular wires take the layer's `WIDTH`, or the width of the
  DEF's nondefault rule (`+ NONDEFAULTRULE`, `TAPERRULE`; `TAPER` is the
  default again); special wires take their own. `RECT` patches are drawn.
- **Wire ends**, per DEF 5.8 "Nets" (regular wiring statement): a regular
  wire reaches past each end by the point's extension value, else the rule's
  `WIREEXT`, else half its width. Per "Special Nets" (special wiring
  statement), a special wire ends at its points unless a point states an
  extension.
- **Vias**, fixed ones of the DEF or LEF and generated ones of the DEF, with
  their orientation.
- **Pins**: the LEF pin shapes under each component's placement, in any of
  the eight orientations, and the shapes of each port of a top-level pin.
  A top-level pin belongs to the net in its `PINS + NET` declaration, even
  when the net has no corresponding `( PIN name )` connection.
  `( * pinName )` stands for the components it does at `connectivity`.

**Joining.** Two shapes of one net on one layer are joined when they overlap
or share an edge of positive length. Two nets are shorted when their shapes
on one layer meet at all, a single corner included. The LEF/DEF 5.8
reference gives no rule for a contact at one point; each side takes the
reading that cannot pass a fault. Layers are joined by a via, whose cuts join
the metal they lie over, and by a pin's port that draws on several.

**Pin ports.** The shapes of one `PORT` are one terminal, joined by the pin:
LEF 5.8 "Macro" (pin statement) calls them strongly connected. Separate ports
of a macro pin or of a top-level pin are separate terminals that drawn metal
must join. A library that means its ports to be joined inside the cell
therefore fails here unless the DEF joins them.

**What is `unverified`.** A part that cannot be drawn leaves its net
`unverified`: an unknown cell, pin, component, via or rule, an unplaced
component or port, a polygon or wire that is not rectilinear, a via with a
`PATTERN` or more than 4 096 cuts, or a via that does not lead from the
wire's layer. Wires are drawn as the GDS stream draws them: a special wire's
bend is joined by a square, and coincident points draw that square when both
ends reach half the width. A bend with an arm shorter than that, or coincident
points with other nonzero reaches, are `shape_unsupported`. With `NOWIREEXTENSIONATPIN` in the LEF, whose value the reader
does not keep, each net is also judged without the default extension of its
regular wire ends, and is `unverified` as `wire_extension_at_pin` where the
two differ in an open, a short or a piece's area. A supply pin's shapes on a `MASTERSLICE` layer named in
`stack.wells` are set aside and counted `well_pins_set_aside`; without that,
a net left apart only at well shapes is `unverified` as `well_unjudged`, not
`fail`. A design of more than 20 000 000 shapes is `unverified` as
`shape_limit`.

**Cost.** The shapes of each layer are searched with a packed tree of
rectangles, and identical shapes of a net are drawn once, so the search does
not compare every pair of shapes. Many distinct shapes piled on one place
still cost the square of their number. On 2026-12-25, on a shared
22-thread Intel Core Ultra 7 155H under other load, a release build of
`ariadne-check` (rustc 1.100.1) took 0.29 s and 109 MiB for 25 000 cells
(125 502 shapes drawn) and 1.36 s and 425 MiB for 100 000 cells (501 002
shapes), the whole run with no external tool present, one run each:

```
python3 tests/fixtures/check/layout/make-grid.py 200 500 /tmp/grid
cargo run --release --bin ariadne-check -- /tmp/grid/request.json
```

(from the `ariadne-pnr` directory; `100 250` for the smaller one).

On the SERV baseline of [`checker-baselines.md`](checker-baselines.md),
routed by OpenROAD and rebuilt on 2026-12-25 with the versions recorded
there, `def_geometry` passes all 774 signal nets and both supply nets (38 195
shapes), as `klt_components` does on its GDS.

**What the layout check judges.** `klt_components` judges the wiring of
`submission.gds` as it is written: `klt components` is given the stream and
nothing is merged, repaired or redrawn first. The points it is asked about
are the centre of each rectangle and the first vertex of each polygon of
every pin, where the LEF puts them under the component's placement and the
DEF puts a top-level pin's port, except the well shapes `stack.wells` sets
aside. It does not compare the layout's wires with
the DEF's routing. A layout can reach every pin by another route than the
DEF's wiring, and both checks still pass; so a `pass` at `def_geometry` says
the DEF's wiring is connected, a `pass` at `klt_components` says the layout
is connected, and neither says the two describe the same wires. The layout is
assumed to share the DEF's origin and scale. Same-layer shapes that touch
are one component to `klt components`, and two conductors join only under a
via the stack declares, so a layout whose cell pins abut, as the abstracts
of a careless LEF can, is shorted whatever its wiring says. The probes are
asked in runs of 2 000, each a run of `klt components` on the whole layout
under its own `stack.timeout_s`, and a component's id is the same in each, so
the number of runs grows with the number of pin shapes. A submission with
more than 1 000 000 pin shapes is `unverified` as `probe_limit`: none is
probed, and it is never partly judged. A pin that gets no probe leaves the
check `unverified` or worse; `pins_unprobed` counts all such pins, and those
past `max_findings` are counted in `omitted`. When there is no answer from
`klt components`, the reason is the check's first finding.

**A deck named by file** (`drc.deck_file`) runs on `--engine klayout`: `klt`
starts the standalone `klayout` application with the deck, as
`klayout -b -r DECK -rd input=LAYOUT -rd report=FILE.lyrdb`, and reads the
report the deck writes. The path ran end to end on 2026-12-24 with `klt
0.10.11.dev996+gb83f9a0a2bd5` and the `klayout` application `0.30.12`: the
fixture's own two-rule deck, `tests/fixtures/check/layout/met1.drc`, reports
`met1.space.1` on `met1_crowded.gds`, and `sky130A.lydrc`, the default deck of
an installed sky130A (`klt pdk decks --pdk sky130A`), reports `m1.2` on the
same layout; each run took about 10 s on that host. Three things hold for a
deck given by file:

- The deck names its report in the two-argument form,
  `report(description, file)`. With `report(file)` alone, KLayout `0.30.12`
  opened the report and never wrote the file, and `klt` ended with `did not
  produce a report file`. PR #90 recorded that the host `klayout` wrote no
  `.lyrdb` under `-b -r`; a deck written that way reproduces it.
- `klt` cannot read which rules a native deck holds, so a run that found
  nothing is `coverage_unknown` and the gate is `unverified`. A deck given by
  file can fail `drc_clean`, never pass it: a `pass` needs a curated deck
  whose coverage `klt` knows. Its `rules_checked` counts the rules that
  reported.
- The report records `deck_hash`, the SHA-256 of the deck file, beside
  `klt_version`, `klayout_version` (the application that ran the deck),
  `klayout_module_version` (the KLayout wheel in `klt`'s own environment) and
  `klayout_version_mismatch`, `klt`'s own flag that the two differ. They
  differed on that host, `0.30.12` against a `klt` tested on `0.30.14`.

**Minimum area.** On a routing layer that states `AREA`, each connected
piece of a net's metal must cover it. A piece is the net's wires, `RECT`
patches, via pads and the pins it connects, on one layer, that overlap or share
an edge; its area is that of their union, so an overlap counts once. One below
the minimum fails as `min_area`, naming the net, the layer, the piece's
bounding box in microns, the area it covers and the area required. A piece
exactly at the minimum passes. A piece no wiring draws, pin metal alone, is not
judged: its area belongs to the cell or floorplan that declares the pin. The
findings share the check's `max_findings` bound and are ordered by net, layer
and bounding box; `under_area` counts them all. A net with a part that cannot
be drawn reports them as `unverified`.

### The antenna check

`antenna_ratios` needs the submitted DEF and the LEF files and no external
tool. It follows the *LEF/DEF 5.8 Language Reference*, Appendix C,
"Calculating and Fixing Process Antenna Violations", and the antenna
statements of "Layer (Routing)", "Layer (Cut)" and "Macro Pin".

**Every request is judged by it.** A request whose LEF states no antenna
ratio is `unverified` with `antenna_rules_missing`. Such a request can no
longer reach the verdict `pass`: `ariadne-check` exits 3 where it could exit 0
before. A violation makes the verdict `fail` and the exit status 1.

**Steps and nodes.** The steps are the routing and cut layers in LEF
declaration order, bottom first. At a step only the metal of that layer and
those below exists. A node is what it connects: same-layer shapes that overlap
or share an edge, a cut and the routing metal next below or above that it
overlaps, and the shapes of one pin `PORT`. A diode or a driver therefore
protects a gate only from the step at which it is connected. The metal is
that of the [DEF geometry check](#the-def-geometry-check): wires with their
ends, `RECT` patches, via pads and cuts, and pin shapes.

**Ratios**, per gate pin, on each layer the pin's node has metal on:

| Kind | Value | Limits |
|---|---|---|
| `partial_area` | `max(0, factor * area * reduce - minus * diff) / (gate + plus * diff)` | `ANTENNAAREARATIO`, `ANTENNADIFFAREARATIO` |
| `partial_side_area` | `sidefactor * side / (gate + plus * diff)`, routing layers only | `ANTENNASIDEAREARATIO`, `ANTENNADIFFSIDEAREARATIO` |
| `cumulative_area` | the partial ratio plus the cumulative one of the previous layer of the same type, or of the other type under `ANTENNACUMROUTINGPLUSCUT` | `ANTENNACUMAREARATIO`, `ANTENNACUMDIFFAREARATIO` |
| `cumulative_side_area` | the partial side ratios of the routing layers so far | `ANTENNACUMSIDEAREARATIO`, `ANTENNACUMDIFFSIDEAREARATIO` |

`area` is the union of the node's shapes on the layer plus its pins'
`ANTENNAPARTIALMETALAREA` (`ANTENNAPARTIALCUTAREA` on a cut layer). `side` is
the perimeter of that union times `THICKNESS`, plus
`ANTENNAPARTIALMETALSIDEAREA`. `gate` and `diff` sum `ANTENNAGATEAREA` and
`ANTENNADIFFAREA` over the node's pins. A ratio equal to its limit passes.
Without diffusion the limit is the smaller of `…AREARATIO` and, when it is a
`PWL` or the layer states `ANTENNAGATEPLUSDIFF`, `…DIFFAREARATIO` at zero;
with diffusion it is `…DIFFAREARATIO` alone. Each oxide model is judged with
its own gate areas and layer statements. A repeated statement's last value is
in force.

A finding's subject is the net, and its message names the instance pin,
layer, kind, ratio, limit and oxide model. Findings are ordered by net, then
layer, pin, model and kind, and bounded by `max_findings`.

**Assumptions**, where the reference is silent or unclear:

- A `PWL` holds its first and last value beyond its points.
- `ANTENNAAREADIFFREDUCEPWL` and `ANTENNAAREAMINUSDIFF` apply to drawn and
  cut area, not to side area, which can only raise a side ratio.
- A pin's gate or diffusion area with `LAYER` holds from that layer up to the
  next one named; a partial area holds on its own layer. Without `LAYER`
  either holds on every layer from the pin's own.
- Supply nets are not judged (`supply_nets_not_judged` counts them). A
  top-level pin brings metal and neither gate nor diffusion.

**Left `unverified`:** an input pin with neither `ANTENNAGATEAREA` nor
`ANTENNADIFFAREA` (`gate_area_missing`); a side-area limit where metal lies on
a layer without `THICKNESS` (`thickness_missing`); gate areas under an oxide
model no layer states a ratio for; wiring that cannot be drawn, with the
codes of the DEF geometry check, in which case a ratio over its limit is
`unverified` too; and a net whose result depends on wire ends under
`NOWIREEXTENSIONATPIN`. `ANTENNAMAX*CAR`, for hierarchical blocks, is not
read: such a LEF does not load. The check repairs nothing.

#### Comparison with OpenROAD

[`scripts/checker/antenna.py`](../scripts/checker/antenna.py) gives
`ariadne-check` and OpenROAD `check_antennas` the same LEF and DEF paths,
prints the input hashes and versions, and compares the violating nets. A
missing tool or input is reported as `"status": "skipped"`.

```sh
cargo build --release -p ariadne-pnr --bin ariadne-check
python3 scripts/checker/antenna.py --checker target/release/ariadne-check \
  --lef ariadne-pnr/tests/fixtures/antenna/antenna.lef \
  --def ariadne-pnr/tests/fixtures/antenna/antenna.def --expect long
python3 scripts/checker/antenna.py --checker target/release/ariadne-check \
  --lef $SUBMISSION/tech.lef --lef $SUBMISSION/cells.lef \
  --def $SUBMISSION/routed.def
```

Measured on 2026-12-29 with OpenROAD `26Q3-1510-g6cb3f2b704`. The SKY130
inputs are the counter [baseline](checker-baselines.md) with `sky130A`
open_pdks `f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`, synthesized with Yosys
`0.67+post` and routed by `klt 0.10.16.dev169+gb56da446577e` on the host
OpenROAD, not in the baseline's pinned container. SHA-256: `tech.lef`
`5de46c6f…`, `cells.lef` `3a3ea4e9…`, `routed.def` `bb8b3e04…`, `tight.tlef`
`c9bfd51a…`.

| Inputs | `ariadne-check` | OpenROAD |
|---|---|---|
| The fixture | net `long`, 2.1 over 1.5 | net `long`, 2.00 over 1.50 |
| SKY130 counter: 73 signal nets, 147 gate pins | no violation, nothing `unverified` | no violation |
| The same with every ratio limit divided by 100 | 72 nets | the same 72 nets |

The third row uses a copy of the PDK's technology LEF with the ratio of every
`PWL` point divided by 100, to make the rules bite; it is no process rule.

The sets agree; individual ratios differ where pin shapes matter. This
version of OpenROAD leaves the area of pin shapes out of a node's metal
(0.01 um2 in the fixture, hence 2.1 against 2.00), while the reference adds it
("Macro Pin", `ANTENNAPARTIALMETALAREA`). This checker therefore reports ratios
at least as high, including extra layers of a violating net, such as the side
area of `li1` pins in the third row.

## Metrics

Each metric is `measured`, with a value and the basis it holds under, or
`unverified`, with a `null` value, the reason and no basis. A measured
metric is never a fault of its own; an `unverified` one holds the verdict at
`unverified` as an `unverified` gate does.

| Metric | Unit | Measured from | Basis |
|---|---|---|---|
| `setup_wns_s`, `setup_tns_s`, `hold_wns_s`, `hold_tns_s` | s | `klt sta` on the submitted DEF with the SPEF | corner, deck digest, extractor, `parasitics`, `clock_mode`, `clock_period_ns` |
| `power_w` | W | the same run's `estimated_power_mw` | the same and `activity_source`, with `activity` and `duty` when the request stated them |
| `cell_area_um2` | um^2 | the LEF `SIZE` of every component with a signal, analog or clock pin | `components`, `physical_only`, `unplaced` |
| `routed_wirelength_um` | um | every wire of the regular nets | `nets`, `special_nets` |
| `max_capacitance_violations`, `max_transition_violations` | count | the same run's electrical limit checks | corner, deck digest, extractor, `parasitics` |

- **Cell area** leaves out a macro whose LEF pins are all power or ground, or
  that has none: a filler, a decap or a tap. With them the number would be
  the core area of the die whatever the design. An unplaced component counts,
  since its cell has its area wherever it goes.
- **Routed wirelength** is the sum of the axis-aligned wires of the `NETS`
  section, vias excluded; the `SPECIALNETS` are counted and left out. A wire
  that runs diagonally leaves the metric `unverified` rather than measured
  longer than it is.
- **Timing, power and the electrical checks** come from one `klt sta` run at
  the request's corner. Its report is read as `klt`'s own `sta.md` documents
  it, and these leave every one of the seven `unverified`: no `klt sta`, a
  `klt` or OpenROAD of another version than its pin, a submitted DEF or SPEF
  that does not read, a run that fails, a report that names no deck, or
  `spef_annotation.annotation_complete` being absent, or `false` for anything
  but unused ports and supply nets (below).
- **An unused port** is a `PINS` entry whose net has no other port and no
  component pin, and that no other net names; a special pin, or a net in
  `SPECIALNETS`, is not one. It has nothing to extract and no path ends on
  it, but `klt sta` counts its net as unnamed by the SPEF, an input as a
  driver without parasitics and an output as an unconstrained endpoint. The
  checker reads the report against the DEF, never editing the SPEF:
  - `annotation_complete: false` is let pass when `reader_warning_count` is 0,
    `delay_changed` is `true`, `design_nets_missing_sample` lists all
    `design_nets_total - design_nets_annotated` nets, each a supply net or
    that of an unused port, and `unannotated_driver_sample` lists all `unannotated_driver_count
    - floating_driver_count` drivers, each an unused input or inout port on
    one of those nets. The basis of each metric then adds `unused_port_nets`
    and `supply_nets`, the number of nets of each kind set aside, leaving out
    a count of zero.
  - A supply net is a `SPECIALNETS` entry of `USE POWER` or `USE GROUND`
    that `NETS` does not also name. A signal SPEF has no parasitics for it.
    A signal net passed off as one is still refused, since its driver is
    then listed without parasitics and is no unused port.
  - `constraint_completeness.status: incomplete` is let pass for the four
    slack metrics when no register is unclocked and the untruncated
    `unconstrained_endpoints.sample` holds only unused output or inout ports.

  A field that is absent, or a list shorter than its count, leaves the report
  as it reads. `klt sta` lists at most 20 names of each kind
  ([klayout-tools#11187](https://github.com/2AMLogic/klayout-tools/issues/11187)),
  so a design with more than 20 unnamed nets or unannotated drivers stays
  `unverified`.
- **Timing** is further read only when `timing_status` is `constrained`,
  `constraint_completeness.status` is `complete`, but for unused ports, and the Liberty reader
  discarded no model. An unconstrained design reports OpenSTA's positive
  sentinel as its worst slack, so the status is what is checked, never the
  sign of the number. **Power** needs `power_basis.activity_source`, and an
  electrical check is read only when `parasitics_source` is `spef` and its
  own `coverage` is `checked`: a check that did not run is `unverified`
  alone, and the others stay measured.

A tool whose reported version does not start with the `version` the request
pins leaves every gate and metric that needs it `unverified`. The report
records each tool's binary name, reported version and pin under `tools`:
`yosys`, `klt`, `openroad` (the binary that ran `check_placement`) and
`openroad_sta`, whose version is the one `klt sta` reported, `null` when no
run did. The `tools.openroad` pin binds both.

A failed tool's message is quoted in its finding, with the paths of the input
files and of the scratch directory rewritten to the names the request uses and
`<scratch>`. Any other path a tool prints, such as one into its own
installation, is quoted as it is.

## What the verdict does not cover

[`checker-baselines.md`](checker-baselines.md) shows what these limits, and
others it found, mean on two real designs.

- **DEF outside the reader's subset.** The reader takes `BLOCKAGES`,
  `REGIONS`, `GROUPS` and the component options `EEQMASTER`, `SOURCE`,
  `HALO`, `ROUTEHALO`, `WEIGHT` and `REGION`. A statement or option it does
  not model, such as `PROPERTYDEFINITIONS`, `+ PROPERTY`, `+ MASKSHIFT` or a
  special net's `+ SHAPE`, leaves a submission `unverified` at
  `inputs_unchanged` and `def_netlist_agree`.
- **Regions, groups and component options against the floorplan.** They are
  read and their references checked in the submission, and no gate compares
  them with the reference DEF: a dropped region, group or halo is not
  reported.
- **What keep-outs do to placement.** `placement_legal` is OpenROAD's
  judgement. OpenROAD `26Q3-1510-g6cb3f2b704` reports a cell on a hard
  placement blockage as `outside_rows`; its handling of `SOFT` and `PARTIAL`
  blockages, regions and halos has not been tested here. The same version
  rejects a DEF that has `EEQMASTER`, `ROUTEHALO` or a blockage `MASK`, and
  omits `EXCEPTPGNET` and a layer blockage's polygons from the DEF it writes,
  so a submission it rewrote fails `blockages` for a reference polygon. The
  metrics of this crate ignore blockages, regions, groups and halos.
- **Sequential equivalence beyond register correspondence.** The engine
  matches registers by name. A latch, a memory, a `statetable` or a bank cell,
  one with an `ff_bank` or `latch_bank` group, is `unverified` before `klt`
  runs; so is a renamed, retimed or cloned register and an opaque macro
  instance.
- **Hierarchical netlists** are `unverified`: the checker reads one module.
- **A cell with a bus pin** leaves `equivalence` `unverified`: `klt equiv`
  proves nothing for it. `def_netlist_agree` still holds.
- **Supply nets.** The netlist comparison does not judge a supply, and a DEF
  supply that the netlist does not carry is set aside at `connectivity`. The
  checker cannot tell a supply net in the netlist, so a netlist that
  connects power pins is held to the DEF for them: one whose DEF nets them
  as `SPECIALNETS` fails `connectivity` with `net_missing_from_def` for
  each.
- **Well ties.** With `stack.wells`, whether the layout ties each well to
  its supply is not judged, by this check or by any other here but what
  `klt drc`'s deck happens to check.
- **Spacing and width in the DEF.** `def_geometry` judges what the DEF's
  metal joins and touches, and its minimum area, not spacing, width,
  enclosure or any other design rule, and not resistance. Cell obstructions and unconnected component pins are
  not drawn, so a wire over either is not reported.
- **The DEF against the layout.** Nothing compares the wires of
  `submission.gds` with those of the DEF. OpenROAD's `check_power_grid -net`
  is not used: measured on 2026-12-24 with OpenROAD `26Q3-1510-g6cb3f2b704`
  on an earlier form of this fixture, with `-error_file`, it reported every
  instance whose pin the wiring did not reach but one, the instance first in
  its own order; with every instance reached it still reported the top-level
  supply pin as an unconnected shape and failed, whatever the pin's
  rectangle, `SPECIAL` mark or placement; and without a top-level supply pin
  it refused with `PSM-0025`.
- **A DEF OpenROAD will not read** leaves `placement_legal` `unverified` as
  `tool_failed`, whatever this crate's reader made of it.
- **Timing at other corners.** The report times one corner, the one the
  request names, with the clock and the activity the request states.
- **Signal integrity**, and the parasitics themselves: the checker reads the
  SPEF it is given and records who extracted it; it does not extract.
- **A PDK's own LEF and Liberty.** `klt sta` resolves them from
  `cell_library` and `corner` of an installed PDK, not from the request's
  `lef` and `liberty`. The deck it timed against is in each metric's basis
  by name and digest, so a request whose Liberty differs from the deck is
  visible, not silent.

## Tests and evidence

`cargo test -p ariadne-pnr --test check_antenna` holds `antenna_ratios` to
ratios worked out by hand, and needs no tool.

`cargo test -p ariadne-pnr --test check` seeds one fault per gate into a copy
of the fixture. The tests that need `yosys` and `klt` print `SKIPPED` and
return when either is not on `PATH`, those that need OpenROAD when it is not,
and the `deck_file` tests when no standalone `klayout` application is; the
one that runs a PDK's deck is skipped again without an installed sky130A. CI
installs none of these, so a skipped run is not evidence of a
verdict. The unit tests of `src/check/netlist.rs` need no tool: they read JSON
in the form Yosys writes for buses declared `[2:1]`, `[1:2]`, `[-1:0]`,
`[3:3]` and `[4:3]`, and hold the endpoints to the declared indices. Those of
`src/check/gates.rs` read a DEF that declares `<>` and `{}`, and hold that a
bus bit is compared as `name[i]` whichever pair its file declares. Recorded
locally on 2026-12-24 with Yosys `0.67+post (git sha1
b8e7da6f40ae8f552c116bf6c359b07c6533e159)`, `klt 0.10.11.dev938+gcd3c57e858b3`
with KLayout `0.30.14` (curated sky130 deck content hash
`sha256:9ed4b5a05d05973cbf151d76ae5b7afc538110d59a448b83aa5c6b73deedb084`,
156 rules enforced) and OpenROAD `26Q3-1510-g6cb3f2b704`, on an 8-vCPU Linux
host with all three installed; 35 tests in 179 s with `--test-threads=2`.
After merging `main` at `89d3098` the same target has 38 tests, which passed in
139 s with `--test-threads=2` on a 16-vCPU host with the same Yosys and
OpenROAD, `klt 0.10.11.dev670+ge2af956e0845` and the `klayout` CLI `0.30.12`.
After merging `main` at `2143cd9` the target has 39 tests, which passed in
197 s with the same command on an 8-vCPU Linux host with all three installed.
Later on 2026-12-24, with Yosys as above, `klt 0.10.11.dev996+gb83f9a0a2bd5`,
the `klayout` application `0.30.12`, OpenROAD `26Q3-1510-g6cb3f2b704` and a
sky130A install under `~/.ciel`, the six DRC tests passed in 64 s and the
whole target, 42 tests, in 299 s, with `--test-threads=2`, none skipped.
After merging `main` at `387b675`, with the `( * pinName )` rows below, the
target has 47 tests, which passed in 278 s with the same command and the
same tools, none skipped. After merging `main` at `7e68c40`, with the
layouts of the routed design below, the target has 55 tests, which passed in
146 s with the same command, none skipped, on an 8-vCPU Linux host with
Yosys as above, `klt 0.10.11.dev1010+ge19c26bd1055`, OpenROAD
`26Q3-1510-g6cb3f2b704` and the `klayout` application `0.30.12`. After
merging `main` at `0badc25`, with the bus bit and supply net tests, the target
has 64 tests, which passed in 320 s with the same command, none skipped, on a
16-vCPU Linux host with Yosys and OpenROAD as above, `klt
0.10.11.dev1159+gdfacaa51dee3` and the `klayout` application `0.30.12`. After
merging `main` at `c368672`, with the changed-logic test after a register
(#165), the target has 79 tests, which passed in 511 s with the same command,
none skipped, on a 16-vCPU Linux host with Yosys and OpenROAD as above, `klt
0.10.14.dev1239+ga53d10ccab03` and the `klayout` application `0.30.12`, under
a load average of 20 to 55:

| Test | Result |
|---|---|
| `routed.def`, the complete submission | every gate `pass` except `drc_clean`, `unverified` with `deck_missing` since no layout or deck is named; verdict `unverified`. `placement_legal` counts 7 instances, `nets_routed` 8 routed nets, `power_connected` 16 pins of 16 |
| `output.def`, the floorplan with no wiring and no supply nets | `nets_routed` `fail`, 8 `net_unrouted`; `power_connected` `fail`, 14 `power_pin_disconnected`; verdict `fail` |
| `u_inv0` placed on `u_dff0` | `placement_legal` `fail`, `overlap` on `u_inv0`, naming `u_dff0`; the wiring is untouched, so `nets_routed` still `pass` |
| `u_inv0` at x = 4500, off its site | `placement_legal` `fail`, `off_site`; `routed.def` byte-identical before and after the run and no file added beside it |
| `u_inv0` at x = 20000, outside the die; `u_inv0` unplaced | `placement_legal` `fail`, `outside_rows`; `unplaced` |
| the wiring of `n_5` removed | `nets_routed` `fail`, `net_unrouted` on `n_5`; 7 routed |
| both supply nets written `( * VPWR )` and `( * VGND )` | `power_connected` `pass`, 16 pins of 16 |
| `u_inv2/VPWR` removed from the `VPWR` net | `power_connected` `fail`, `power_pin_disconnected` on `u_inv2/VPWR`; 15 of 16 connected |
| `u_inv2 VPWR` added to the signal net `n_6` | `power_connected` `fail`, `power_pin_wrong_use` on `u_inv2/VPWR` |
| `layout/met1_crowded.gds`, two met1 runs 0.05 µm apart, with deck `sky130` | `drc_clean` `fail`, `drc_violation` on `met1.space.1` at `(1000 0)-(1050 1000)` DBU |
| `layout/met1_spaced.gds`, the same runs 0.35 µm apart | `drc_clean` `pass`; `rules_checked` 6, `layers_without_rules` 0, the deck hash above recorded |
| `layout/met1.drc` by `deck_file`, on `layout/met1_crowded.gds` | `drc_clean` `fail`, `drc_violation` on `met1.space.1` at `(1000 0)-(1050 1000)` DBU; the layout byte-identical before and after the run and nothing left beside it |
| the same deck on `layout/met1_spaced.gds` | `drc_clean` `unverified`, `coverage_unknown`; `deck` `met1.drc` and `deck_hash` the digest of that file |
| `sky130A.lydrc` by `deck_file`, on the crowded and then the spaced layout | `fail`, `drc_violation` on `m1.2`; then `unverified`, `coverage_unknown` |
| a deck that writes no report, by `deck_file` | `unverified`, `tool_failed`, quoting the application's own error and naming the deck as the request does; the deck's digest still recorded under `inputs` |
| no layout, no deck, an absent layout, deck `nope`, no `klt`, a `klt` pin of `0.0`; no OpenROAD, an OpenROAD pin of `0.0` | `unverified`: `layout_missing`, `deck_missing`, `input_unreadable`, `tool_failed` quoting `unknown deck 'nope'`, `tool_missing`, `tool_version_mismatch`; never `pass` |
| clean submission | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` |
| two runs of the same request | byte-identical reports |
| `u_dff1` removed from the netlist and the DEF | `inputs_unchanged` `fail`, `sequential_instance_removed` |
| a placement blockage in both DEFs and `+ SOURCE` in the submitted one | `inputs_unchanged`, `def_netlist_agree` `pass` |
| that blockage shrunk, or made `SOFT`, in the submitted DEF | `inputs_unchanged` `fail`, `blockage_missing` |
| `q[1]` moved in the DEF | `inputs_unchanged` `fail`, `port_moved` |
| `u_dff1` retyped to a flop with a clear | `inputs_unchanged` `fail`, `sequential_instance_retyped` |
| `u_inv0` made a buffer | `equivalence` `fail`, `not_equivalent`, counterexample confirmed by simulation |
| `u_inv2` made a buffer, the inverter after a register (`klt 0.10.14.dev1239+ga53d10ccab03`) | `equivalence` `fail`, `not_equivalent`, counterexample confirmed by simulation, first at cycle 1 |
| a DEF net rewired; a DEF cell changed | `def_netlist_agree` `fail`, `net_missing_from_netlist` and `net_missing_from_def`; `instance_model_differs` |
| both buses renumbered `[2:1]`; both renumbered `[1:2]`, in the netlists and in both DEFs | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` |
| on the `[2:1]` fixture, `n_3` wired to `PIN d[1]` instead of `PIN d[2]` | `def_netlist_agree` `fail`, one `net_missing_from_netlist` and one `net_missing_from_def`; `equivalence` `pass` |
| the clock declared `[3:3]` and named `clk[3]` in both DEFs | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` |
| `u_buf0` replaced by `LC_BUSAND_1` of `bus.lib`, its DEF pins `A[4]` and `A[3]`; then `A[1]` and `A[0]` | `def_netlist_agree` `pass`; then `fail`, `net_missing_from_netlist` and `net_missing_from_def`. `equivalence` is `unverified` both times, because `klt equiv` stops at the bus pin |
| the submitted DEF rewritten with `BUSBITCHARS "<>"`, every `d[i]` and `q[i]` in it `d<i>` and `q<i>`; then the reference DEF `<>` and the submitted `[]` | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` both times |
| on the `<>` DEF, `q<1>` moved; separately, the two bits of `d` swapped between `n_0` and `n_3` | `inputs_unchanged` `fail`, `port_moved` `q[1]`; `def_netlist_agree` `fail`, two `net_missing_from_netlist` and two `net_missing_from_def` |
| `VPWR` and `VGND` under `NETS` with `+ USE POWER` and `+ USE GROUND` | `def_netlist_agree` `pass`; `connectivity` counts `supply_nets_set_aside: 2` beside `def_nets: 10` and `netlist_nets: 8` |
| the same supplies, with `n_5` rewired; separately, a net named `VPWR` with no `USE` | `def_netlist_agree` `fail`, one `net_missing_from_netlist` and one `net_missing_from_def`, the two supplies still set aside; then `fail`, `net_missing_from_netlist`, and nothing set aside |
| a powered netlist: `VPWR` and `VGND` declared signal pins of every cell that has one, ports of both netlists, connected on every instance, and netted under `NETS` in the DEF; then `PIN VPWR` dropped from the DEF net | `def_netlist_agree` `pass`, no net set aside; then `fail`, `net_missing_from_def` on `PIN VPWR` and `net_missing_from_netlist` on `VPWR`, nothing set aside |
| a `USE GROUND` net added over `u_inv0 A`, `u_inv2 A` and `u_inv0 VGND`; separately, one that repeats the two pins of `n_5` | `def_netlist_agree` `fail`, `net_missing_from_netlist` on `VGND`; then `fail`, `supply_net_short` on `VGND` |
| no `klt`; no `yosys`; a version that differs from its pin | `unverified`, `tool_missing` or `tool_version_mismatch`, never `pass` |
| reference DEF absent | `unverified`, `input_unreadable` |
| a latch in both netlists | `equivalence` `unverified`, `unsupported_sequential_cell` |
| every `ff` group rewritten as `ff_bank (IQ, IQN, 1)`; separately, `u_dff0` a latch in both netlists and every `latch` group rewritten as `latch_bank (IQ, IQN, 1)`, on 2026-12-24 with the same tools and a stand-in `klt` that refuses `equiv` | `sequential_cells` `pass`, `sequential: 2` and `resized: 1`, and `equivalence` `unverified`, `unsupported_sequential_cell`; `u_dff1` retyped to `LC_DFFR_1` or `LC_DFF_2` made a bank of two bits, and `u_dff0` retyped to a latch bank of the inverted function: `fail`, `sequential_instance_retyped`; either removed from the netlist: `fail`, `sequential_instance_removed` |
| `clk` written `( PIN clk ) ( * CLK )` and `n_0` `( PIN d[0] ) ( * A )`; then `clk` `( PIN clk ) ( u_dff0 CLK ) ( * CLK )` | `def_netlist_agree` `pass` both times: 8 DEF nets of 8 netlist nets, no finding |
| the netlist clocks `u_dff1` from a wire of its own, the DEF `clk` written `( PIN clk ) ( * CLK )` | `def_netlist_agree` `fail`: `net_missing_from_netlist` on `clk`, `net_missing_from_def` on the netlist's clock and on `u_dff1 CLK` |
| `clk` written `( PIN clk ) ( * CLK )`, and a new net `n_7 ( u_dff1 CLK )` | `def_netlist_agree` `fail`: `clk` joins `["PIN clk", "u_dff0 CLK"]`, so `net_missing_from_netlist` on `clk` and on `n_7`, and `net_missing_from_def` on the netlist's clock |
| `n_6` given `( * NOPE )` as well | `def_netlist_agree` `unverified`, `wildcard_matches_nothing` on `n_6` and no net failed; `clk` written `( PIN clk ) ( * CLCK )`: `fail`, `wildcard_matches_nothing` on `clk` beside the two mismatches |
| `u_nand0 LC_NAND2_1` placed and its cell left out of `cells.lib`, `clk` written out; then `clk` written `( PIN clk ) ( * CLK )` | `connectivity` `pass`, with `cell_unknown` in `instances`; then `def_netlist_agree` `unverified`, `wildcard_cell_unknown` on `u_nand0` beside `cell_unknown`, and no net failed |
| `layout/routed.gds`, a drawing of the routed design with a supply network, and `stack` naming `M1`, `M2` and `V1` | `nets_routed` and `power_connected` `pass`, each with its DEF check and `klt_components`: 10 components, 33 probes all found, 8 signal nets and 16 supply pins; the layout byte-identical before and after the run and nothing left beside it |
| `layout/routed_open.gds`, `n_4` wired up to a missing via | `nets_routed` `fail`, `net_open` on `n_4`: `u_buf0/A on chip:9, and 1 on chip:8`; `wired` still `pass`, so the DEF alone calls the net routed |
| `layout/routed_short.gds`, an M1 bar across the runs of `n_2` and `n_3` | `nets_routed` `fail`, `net_short` on `n_2` and on `n_3`, each naming the other on `chip:2`; no `net_open` |
| `layout/routed_power.gds`, the via to the `VPWR` rail of `u_buf0` missing | `power_connected` `fail`, `power_pin_unreached` on `u_buf0/VPWR`; `pins` still 16 of 16 and `nets_routed` `pass` |
| the supply nets written `( * VPWR )` and `( * VGND )`, with `layout/routed.gds` | `power_connected` `pass`, `klt_components` 16 pins of 16, the wildcards expanded to their pins |
| `stack` and no layout; no `klt`; a `klt` pin of `0.0`; a stack of `M2` alone; `u_inv0` unplaced | `unverified` at both gates: `layout_missing`, `tool_missing`, `tool_version_mismatch`, `layer_unmapped` on `u_inv0/A`, `pin_unplaced` on `u_inv0/A`; never `pass` |
| `LC_DFF_1`'s `CLK` drawn as 20 001 rectangles in one place, so that 20 033 pin shapes are probed, with each of the four `routed` layouts (`klt 0.10.12.dev16+g9ff9a5764e1a`, 2026-12-25) | `routed.gds`: both gates `pass`, 20 033 probes all found, byte-identical reports; the other three fail as above, on probes past the 20 000th |
| a stack of `M2` alone, no `klt`, `max_findings` 1 and 2; needs no tool | `tool_missing` listed first at both gates, `pins_unprobed` counts every pin with no probe and `omitted` every finding left out |
| `VPB` on `nwell` and `VNB` on `pwell` added to every cell and netted to the supplies, `wells: ["nwell", "pwell"]`, `layout/routed.gds`; run twice | `nets_routed` and `power_connected` `pass`, `well_pins_set_aside: 14`, all 33 probes found; byte-identical reports |
| the same with `LC_BUF_1`'s `VPB` also drawn on `M2`; then `layout/routed_power.gds` | `pass` with 34 probes; then `power_pin_unreached` on `u_buf0/VPWR` and `u_buf0/VPB` |
| the well pins with no `wells` or `wells: ["nwell"]`; `M2` unmapped and named in `wells`; a signal pin moved to `nwell` | `layer_unmapped` on the pin concerned; these need no tool |
| `( * VPB )` dropped from the `VPWR` net | `power_connected` `fail`, 7 `power_pin_disconnected` |
| a request that names no `stack`, with or without a layout | `nets_routed` and `power_connected` have their DEF checks alone, `wired` or `pins` and `def_geometry` |
| `routed_unjoined.def`, whose wiring names every connection and does not make it | `wired` and `pins` `pass`; `def_geometry` fails `VPWR` and `VGND` as open and, for `clk`/`n_0`, `clk`/`n_3`, `n_0`/`n_3`, `n_2`/`VPWR`, `n_2`/`VGND` and `n_5`/`VGND`, as shorted |
| in `routed.def`, the `VPWR` strap one unit short of `u_cap0`; a `VGND` wire over the via of `n_1` | `power_connected` `fail`, `net_open` on `VPWR`; `net_short` on `n_1` and `power_net_short` on `VGND` |
| `u_inv0` moved away from its wiring | `def_geometry` `fail`, `net_open` on `n_0`, where `wired` still passes |

The four layouts under `tests/fixtures/check/layout/` that begin with
`routed` are made by `make-routed.py`, run as `klayout -b -r
make-routed.py`. Each is a drawing of `routed.def` in `M1` (1, 0), `V1`
(2, 0) and `M2` (3, 0): the cells sit where the DEF places them with the
pins `cells.lef` gives them. The wires are spelled out in the script and
follow the DEF's, but for two `VGND` stubs to the flipped cells' rails, which
the layout draws on `M2` and the DEF on `M1`, since OpenROAD's
`check_placement` rejects a vertical special wire on `M2` over a cell.
`routed.gds` has one component per net; each other layout takes one via out
or adds one bar. `tests/check_wiring.rs` holds `def_geometry` on small
designs of its own, with no external tool.

A change that only shows after a register, an inverter made a buffer on the
output of a flop (`u_inv2`), is a confirmed `counterexample` from `klt equiv`
on this fixture, and `equivalence` fails as `not_equivalent`: checked on
2026-12-27 with `klt 0.10.14.dev1239+ga53d10ccab03` (#165). Before the replay
fixes of [klayout-tools#10930](https://github.com/2AMLogic/klayout-tools/issues/10930)
and [klayout-tools#10948](https://github.com/2AMLogic/klayout-tools/issues/10948)
it came back `inconclusive` and the checker reported it `unverified`: the
replay testbench declared a two-bit port one bit wide and changed the data in
the clock edge's own time step, so its simulation never reproduced the
solver's trace. A `klt` from before them still does, and `with_tools()` skips
only when `yosys` or `klt` is missing, so on such a host this test fails
rather than skips. The change before a register (`u_inv0`) was confirmed
throughout. On a
design with a reset, a trace that ends before it defines the registers is
still not reproduced, and the checker reports `unverified`
([`checker-baselines.md`](checker-baselines.md#seeded-faults)).

### The metrics

`cargo test -p ariadne-pnr --test check_metrics` needs no tool. Its `sta`
runs are answered by `tests/fixtures/check/sta-klt.sh`, a stand-in that
replays `sta-report.json` from beside the DEF it is asked to time. That
report is a real one: `klt 0.10.11.dev670+ge2af956e0845` on OpenROAD
`26Q3-1510-g6cb3f2b704`, 2026-12-23, on a five-cell `sky130_fd_sc_hd` design
at `tt_025C_1v80` with a 0.3 ns clock, a propagated clock, a SPEF and global
activity 0.1 at duty 0.5, trimmed to the fields the checker reads. So these
tests are evidence for how the checker reads a report and when it refuses
to, and the stand-in is no evidence about `klt` itself.

| Test | Result |
|---|---|
| the fixture with two routed nets and the recorded report | all nine metrics `measured`; the report's numbers in seconds, watts and counts; area 10 um^2 (five cells of 1.0 by 2.0, the capacitor and the filler left out); wirelength 5.5 um; corner, deck digest, extractor, clock and activity in the basis |
| two runs, from two directories | byte-identical reports |
| no SPEF; no `metrics.sta`; a SPEF that does not read | the seven `sta` metrics `unverified`, `spef_missing`, `sta_not_requested`, `input_unreadable`; area and wirelength measured |
| `timing_status: unconstrained` with the `1e+39` sentinel; constraints `incomplete`; a discarded Liberty model | the four slack metrics `unverified`; power and the electrical checks measured |
| `annotation_complete: false` | the seven `sta` metrics `unverified`, quoting the report's own warning |
| an unused input and output port, the report's account of them | all seven `sta` metrics `measured`, `unused_port_nets` 2 in the basis; two runs byte-identical |
| the same with the two supply nets also unnamed | all seven `sta` metrics `measured`, `supply_nets` 2 in the basis |
| those with a wired net also unnamed; the supply net `USE SIGNAL`, without `USE` or also in `NETS`; a cell driver without parasitics | the seven `sta` metrics `unverified`, `spef_annotation_incomplete` |
| the unused ports with a wired net also unnamed, the port wired in the DEF, a short list, a reader warning, unchanged delays or an absent field | the seven `sta` metrics `unverified`, `spef_annotation_incomplete` |
| the same with another unconstrained endpoint, a truncated list or an unclocked register | the four slack metrics `unverified`, `constraints_incomplete` |
| `max_transition` `coverage: not_run`; `parasitics_source: none`; a `null` count | that metric `unverified` alone, the other check and the rest measured |
| a run that fails; no `klt`; a `klt` or OpenROAD of another version than its pin | `unverified`, `tool_failed`, `tool_missing`, `tool_version_mismatch`; no host path in the report |
| a diagonal wire; a special net; a macro without `SIZE` | `wire_not_axis_aligned`; the special net counted and left out; `macro_without_size` |

The real run behind the recorded report, with the same tools on a Linux host:
`ariadne-check` on that design's request, with the PDK's LEF and Liberty as
its inputs, measured all nine metrics from the real `klt sta` (WNS
-4.26591 ns, TNS -4.41743 ns, hold WNS 0.02652 ns, power 0.6458 mW, area
51.2992 um^2, one max-capacitance and two max-transition violations), and two
runs were byte-identical. The same request with a SPEF naming one net of
eight, which `klt sta` still reports finite slack for, left the seven `sta`
metrics `unverified`, `spef_annotation_incomplete`; without I/O delays it
left the four slack metrics `unverified`, `timing_unconstrained`. Reproduce
it with a request like the `metrics` block above on any small placed design
of an installed PDK. Submissions written by OpenROAD at a real PDK are in
[`checker-baselines.md`](checker-baselines.md).

Unused ports were run live on 2026-12-25 with `klt
0.10.12.dev16+g9ff9a5764e1a`, OpenROAD `26Q3-1510-g6cb3f2b704` and Yosys
`0.67+post`, on an `inv_1` into a `dfxtp_1` of `sky130_fd_sc_hd` at
`tt_025C_1v80`, unrouted, with a hand-written SPEF of its four wired nets.
`ariadne-check` measured all seven `sta` metrics with the design alone and
with an unused input, output or inout port, with or without a `NETS` entry,
and with bus-bit names; each of two runs was byte-identical. It left them
`unverified`, `spef_annotation_incomplete`, when the SPEF also omitted the
inverter's output net, with or without an unused port; when a net joining an
input port to an output port was omitted; and with 25 unused inputs, more
than the report lists. An unused output port also made `klt sta` report the
constraints `incomplete`.
