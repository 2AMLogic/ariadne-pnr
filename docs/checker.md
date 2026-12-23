# The checker

`ariadne-check` judges a finished place-and-route submission against the
design inputs it came from, whatever tool made the submission. It is the
command, the report, the first three gates (#80) and the metrics (#82) of
#78. The layout gates (#81) extend the same report.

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
- **What `klt` does, the checker runs.** Equivalence is `klt equiv` with
  `engine: "yosys-sequential"`, run as an external program at a pinned
  version; its request and response are used as documented in its own
  `equiv.md`, not redefined. The layout gates do the same with `klt drc`,
  `klt lvs`, `klt extract` and `klt sta`.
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
   by Yosys (`read_liberty -lib`, `hierarchy -check -top`, `opt_clean`,
   `write_json`), so the DEF and the netlist are always read by two
   independent programs. The crate reads no Verilog at all.

What is not covered: a bug in this DEF reader that affects the reference and
the submission alike, such as a misread coordinate, would pass both. #83
compares an OpenROAD baseline through the same reader, which is the first
check against that risk.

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
under the engine's own default, and the report says so. `tools.openroad`
pins the engine `klt sta` reports, which `klt` runs from `PATH`.

## Gates

Each gate is `pass`, `fail` or `unverified`, and so is each check it is made
of. The verdict is `fail` when any gate fails, else `unverified` when any is
unverified, else `pass`. It is never `pass` while a gate is not `pass`.

| Gate | Checks | Holds |
|---|---|---|
| `inputs_unchanged` | `die` | The `DIEAREA` equals the reference, compared in a common scale |
| | `ports` | Every port of the input netlist is in the submitted netlist with the same direction and width and in the DEF with the same direction; a pin the reference DEF places is at the same place and orientation. A pin the reference does not place is `unverified`, since a move cannot be judged |
| | `fixed_instances` | Every component the reference DEF holds `FIXED` or `COVER`, which is how a floorplan holds its macros and pads, is in the submission with the same cell, place and orientation |
| | `sequential_cells` | Every instance of a cell with an `ff`, `latch`, `memory` or `statetable` group is in the submitted netlist with a cell of the same state: the same kind, the same attributes and the same signal pins. Another drive strength of the same function passes and is counted as `resized`; a removed instance or another function fails |
| `def_netlist_agree` | `instances` | Every netlist instance is a DEF component with the same name and cell. A DEF component the netlist does not instantiate fails unless its Liberty cell has no signal pin (`physical_only`); a cell the Liberty files do not describe is `unverified` |
| | `connectivity` | Every regular DEF net joins the same endpoints as a netlist net and the other way round, except a net declared `USE POWER` or `USE GROUND` that no netlist net joins, which is set aside and counted as `supply_nets_set_aside`. Net names are not compared |
| `equivalence` | `yosys-sequential` | `klt equiv` proves the submitted netlist equivalent to the input. `equivalent` passes; a `counterexample` that the engine's simulation reproduced fails; a counterexample nobody reproduced, `inconclusive`, a scope error, a timeout or a missing `klt` is `unverified` |
| `placement_legal`, `nets_routed`, `power_connected`, `drc_clean` | | Reserved for #81: `unverified`, `not_implemented` |

A bus bit is compared by the index its declaration gives it, so a bus that
is not numbered from 0 is neither a fault nor left unverified. Yosys records
`offset` on a port whose range does not start at 0 and `upto` on one that
ascends, and bit `i` of an `n`-bit bus, counting from the least significant,
is then `offset + i`, or `offset + n - 1 - i` when it ascends. So `d[2:1]`
names its two bits `d[1]` and `d[2]`, `d[1:2]` names them `d[2]` and `d[1]`,
and a one-bit port declared `[3:3]` is `d[3]`. The same record on the port of
a cell's module numbers the pins of its instances: a cell with the bus
`A[4:3]` has the pins `A[3]` and `A[4]` on an instance, whether the cell is a
Liberty cell or a Verilog black box. A scalar port is named bare, as before.
The DEF must use these names; one that numbers the same bits from 0 fails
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
Only a net that no netlist net joins is set aside. A supply the netlist does
carry, because its Liberty declares the pin as a signal pin, is compared
like any other net and passes or fails on its endpoints; so does every net
whose `USE` is not `POWER` or `GROUND`, whatever its name.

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
  `spef_annotation.annotation_complete` being `false` or absent.
- **Timing** is further read only when `timing_status` is `constrained`,
  `constraint_completeness.status` is `complete` and the Liberty reader
  discarded no model. An unconstrained design reports OpenSTA's positive
  sentinel as its worst slack, so the status is what is checked, never the
  sign of the number. **Power** needs `power_basis.activity_source`, and an
  electrical check is read only when `parasitics_source` is `spef` and its
  own `coverage` is `checked`: a check that did not run is `unverified`
  alone, and the others stay measured.

A tool whose reported version does not start with the `version` the request
pins leaves every gate and metric that needs it `unverified`. The report
records each tool's binary name, reported version and pin under `tools`;
`openroad`'s version is the one `klt sta` reported, `null` when no run did.

A failed tool's message is quoted in its finding, with the paths of the input
files and of the scratch directory rewritten to the names the request uses and
`<scratch>`. Any other path a tool prints, such as one into its own
installation, is quoted as it is.

## What the verdict does not cover

- **DEF outside the reader's subset.** OpenROAD writes statements this reader
  refuses, such as `BLOCKAGES`, `GROUPS` and component options other than
  placement. Such a submission is `unverified` at `inputs_unchanged` and
  `def_netlist_agree` until the reader models them or another program reads
  the DEF.
- **Sequential equivalence beyond register correspondence.** The engine
  matches registers by name. A latch, a memory or a `statetable` cell is
  `unverified` before `klt` runs; so is a renamed, retimed or cloned register
  and an opaque macro instance.
- **Hierarchical netlists** are `unverified`: the checker reads one module.
- **A port declared `[0:0]`.** Yosys writes it exactly as a scalar, so the
  checker names it `name` where the DEF names it `name[0]`, and
  `connectivity` fails a correct submission. Declare a one-bit port as a
  scalar, or with another index such as `[3:3]`.
- **A cell with a bus pin** leaves `equivalence` `unverified`: `klt equiv`
  proves nothing for it. `def_netlist_agree` still holds.
- **Supply nets.** The wiring of a supply is not judged here, and a DEF
  supply that the netlist does not carry is set aside at `connectivity`. The
  checker cannot tell a supply net in the netlist, so a netlist that
  connects power pins is held to the DEF for them: one whose DEF nets them
  as `SPECIALNETS` fails `connectivity` with `net_missing_from_def` for
  each.
- **Everything reserved above:** routing, placement legality, power and DRC.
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

`cargo test -p ariadne-pnr --test check` seeds one fault per gate into a copy
of the fixture. The tests that need `yosys` and `klt` print `SKIPPED` and
return when either is not on `PATH`; CI installs neither, so a skipped run is
not evidence of a verdict. The unit tests of `src/check/netlist.rs` need no
tool: they read JSON in the form Yosys writes for buses declared `[2:1]`,
`[1:2]`, `[-1:0]`, `[3:3]` and `[4:3]`, and hold the endpoints to the declared
indices. Those of `src/check/gates.rs` read a DEF that declares `<>` and
`{}`, and hold that a bus bit is compared as `name[i]` whichever pair its
file declares. Recorded locally on 2026-12-23 with Yosys
`0.67+post (git sha1 b8e7da6f40ae8f552c116bf6c359b07c6533e159)` and `klt
0.10.11.dev670+ge2af956e0845`, on a Linux host with both installed:

| Test | Result |
|---|---|
| clean submission | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass`; verdict `unverified` because the reserved gates are |
| two runs of the same request | byte-identical reports |
| `u_dff1` removed from the netlist and the DEF | `inputs_unchanged` `fail`, `sequential_instance_removed` |
| `q[1]` moved in the DEF | `inputs_unchanged` `fail`, `port_moved` |
| `u_dff1` retyped to a flop with a clear | `inputs_unchanged` `fail`, `sequential_instance_retyped` |
| `u_inv0` made a buffer | `equivalence` `fail`, `not_equivalent`, counterexample confirmed by simulation |
| a DEF net rewired; a DEF cell changed | `def_netlist_agree` `fail`, `net_missing_from_netlist` and `net_missing_from_def`; `instance_model_differs` |
| both buses renumbered `[2:1]`; both renumbered `[1:2]`, in the netlists and in both DEFs | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` |
| on the `[2:1]` fixture, `n_3` wired to `PIN d[1]` instead of `PIN d[2]` | `def_netlist_agree` `fail`, one `net_missing_from_netlist` and one `net_missing_from_def`; `equivalence` `pass` |
| the clock declared `[3:3]` and named `clk[3]` in both DEFs | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` |
| `u_buf0` replaced by `LC_BUSAND_1` of `bus.lib`, its DEF pins `A[4]` and `A[3]`; then `A[1]` and `A[0]` | `def_netlist_agree` `pass`; then `fail`, `net_missing_from_netlist` and `net_missing_from_def`. `equivalence` is `unverified` both times, because `klt equiv` stops at the bus pin |
| the submitted DEF rewritten with `BUSBITCHARS "<>"`, every `d[i]` and `q[i]` in it `d<i>` and `q<i>`; then the reference DEF `<>` and the submitted `[]` | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` both times |
| on the `<>` DEF, `q<1>` moved; separately, the two bits of `d` swapped between `n_0` and `n_3` | `inputs_unchanged` `fail`, `port_moved` `q[1]`; `def_netlist_agree` `fail`, two `net_missing_from_netlist` and two `net_missing_from_def` |
| `VPWR` and `VGND` under `NETS` with `+ USE POWER` and `+ USE GROUND` | `def_netlist_agree` `pass`; `connectivity` counts `supply_nets_set_aside: 2` beside `def_nets: 10` and `netlist_nets: 8` |
| the same supplies, with `n_5` rewired; separately, a net named `VPWR` with no `USE` | `def_netlist_agree` `fail`, one `net_missing_from_netlist` and one `net_missing_from_def`, the two supplies still set aside; then `fail`, `net_missing_from_netlist`, and nothing set aside |
| a powered netlist: `VPWR` and `VGND` declared signal pins of every cell that has one, ports of both netlists, connected on every instance, and netted under `NETS` in the DEF; then `PIN VPWR` dropped from the DEF net | `def_netlist_agree` `pass`, no net set aside; then `fail`, `net_missing_from_def` on `PIN VPWR` and the DEF supply set aside |
| no `klt`; no `yosys`; a version that differs from its pin | `unverified`, `tool_missing` or `tool_version_mismatch`, never `pass` |
| reference DEF absent | `unverified`, `input_unreadable` |
| a latch in both netlists | `equivalence` `unverified`, `unsupported_sequential_cell` |

A change that only shows after a register, such as an inverter made a buffer
on a flop's output, came back `inconclusive` from `klt equiv` on this
fixture: its counterexample search starts from an all-zero state and its
simulation did not reproduce the trace. The checker reports that
`unverified`. The changed-logic fixture puts the change before a register,
where `klt equiv` returns a confirmed `counterexample`.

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
of an installed PDK. Not verified live: a submission written by a
place-and-route tool, and a routed DEF at a real PDK, which #83 supplies.
