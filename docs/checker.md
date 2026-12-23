# The checker

`ariadne-check` judges a finished place-and-route submission against the
design inputs it came from, whatever tool made the submission. It is the
command, report and gates of #78 (#80, #81). The metrics (#82) extend the
same report.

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
   by Yosys (`read_liberty -lib`, `hierarchy -check -top`, `opt_clean`,
   `write_json`), so the DEF and the netlist are always read by two
   independent programs. The crate reads no Verilog at all.

What is not covered: a bug in this DEF reader that affects the reference and
the submission alike, such as a misread coordinate, would pass both. #83
compares an OpenROAD baseline through the same reader, which is the first
check against that risk.

The layout gates are held to this in different degrees.

- **`placement_legal` is independent.** OpenROAD reads the DEF and the LEF
  files from the paths the request names, and the checker never writes a DEF
  of its own for it: the submission is judged as written, never repaired or
  legalised first. A cell off its site, which a repair pass would snap back,
  is reported as `off_site`.
- **`nets_routed` and `power_connected` are the crate's own reader judging
  the submission with no reference side.** They read wiring and net
  membership, which a reader bug could misread the same way the engine's
  writer wrote it. The independent check of where wiring reaches is `klt
  lvs` on a layout, which needs the geometry merge #81 asks klayout-tools
  for; until then these two gates say only what the DEF declares.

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
| `submission.def`, `submission.netlist` | `submission_def`, `submission_netlist` |
| `submission.gds` | `submission_gds`: the layout `drc_clean` runs on, a GDSII or OASIS stream; optional |
| `drc.deck_file` | `drc_deck`: a PDK's native deck for `--engine klayout`; optional |

Every file is recorded in the report under `inputs` by role, by the path the
request names and by the SHA-256 of its content.

`tools.openroad` names the OpenROAD binary like the other tools, `-version`
answering for it. `drc` names the deck: `deck` is a curated `klt drc` deck
(`sky130`, `gf180mcu`, ...), `deck_file` a native deck for
`--engine klayout`, never both; `top` is the cell to check when the stream
has more than one, and `timeout_s` bounds the run, 300 by default.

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
| | `connectivity` | Every regular DEF net joins the same endpoints as a netlist net and the other way round. Net names are not compared |
| `equivalence` | `yosys-sequential` | `klt equiv` proves the submitted netlist equivalent to the input. `equivalent` passes; a `counterexample` that the engine's simulation reproduced fails; a counterexample nobody reproduced, `inconclusive`, a scope error, a timeout or a missing `klt` is `unverified` |
| `placement_legal` | `check_placement` | OpenROAD's `check_placement` on the submitted DEF and LEF files finds nothing: no cell unplaced (`unplaced`), off a site (`off_site`), outside the rows (`outside_rows`), overlapping another (`overlap`, naming both cells) or violating its padding (`padding`). A legal placement counts `instances`. Without OpenROAD, or with a version that differs from its pin, `unverified` |
| `nets_routed` | `wired` | Every regular net with two or more connections carries wiring (`+ ROUTED`, `+ FIXED` or `+ COVER`); one without fails as `net_unrouted`. Nets of one connection are counted `single_pin`, a regular net of `USE POWER` or `GROUND` is left to the power gate and counted `supply`, and a routed net counts `routed` |
| `power_connected` | `pins` | Every pin the LEF declares `USE POWER` or `USE GROUND` is named by a net of that use, in `NETS` or `SPECIALNETS`, and so is every such top-level pin. A pin no net names fails as `power_pin_disconnected`; one on a net of another use, or of no declared use, as `power_pin_wrong_use`. Each pin counts `pins` and each matched one `connected` |
| `drc_clean` | `klt_drc` | `klt drc` on `submission.gds` with the request's deck. `status: clean` passes and records the deck's name, content hash, release state, the `klt` and KLayout versions, the rules checked and skipped and the layers in the stream no rule covers; `violations` fails, one `drc_violation` per finding up to `max_findings`, subject the rule, with `violations` counting the deck's own total. `clean_partial` is `coverage_partial`, `coverage_unknown` and `not_checked` are `coverage_unknown`, and a deck that does not run is `tool_failed`: all `unverified`. No deck named is `deck_missing`, no layout `layout_missing`, a layout that cannot be read `input_unreadable`, no `klt` `tool_missing` |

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

The nine metrics of #82 are reserved: each is listed with its unit, status
`unverified` and a `null` value.

A tool whose reported version does not start with the `version` the request
pins leaves every gate that needs it `unverified`. The report records each
tool's binary name, reported version and pin under `tools`: `yosys`, `klt`
and `openroad`.

A curated `clean` is not "zero DRC violations" on its own: the curated
sky130 deck of `klt 0.10.11` enforces 156 rules and leaves 346 unenforced
(`klt deck info --deck sky130`). The report's `deck_hash`, `deck_released`
and `layers_without_rules` details say which deck ran and what it did not
look at; the gate passes on what the deck checked, and the deck is the
request's choice.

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
- **Where wiring reaches.** `nets_routed` sees that a net has wiring, not
  that the wiring joins its pins: a net wired up to an open passes.
  `power_connected` sees that a supply net names each supply pin, not that
  the net's wiring reaches it: a pin named but never wired to passes.
  OpenROAD's `check_power_grid -net` and `klt lvs` on a layout judge that,
  and need a layout or a supply network the fixture here does not have.
- **A DEF OpenROAD will not read** leaves `placement_legal` `unverified` as
  `tool_failed`, whatever this crate's reader made of it.
- **Timing, power and signal integrity**, the metrics of #82.

## Tests and evidence

`cargo test -p ariadne-pnr --test check` seeds one fault per gate into a copy
of the fixture. The tests that need `yosys` and `klt` print `SKIPPED` and
return when either is not on `PATH`, and those that need OpenROAD when it is
not; CI installs none of the three, so a skipped run is not evidence of a
verdict. The unit tests of `src/check/netlist.rs` need no tool: they read JSON
in the form Yosys writes for buses declared `[2:1]`, `[1:2]`, `[-1:0]`,
`[3:3]` and `[4:3]`, and hold the endpoints to the declared indices. Recorded
locally on 2026-12-23 with Yosys `0.67+post (git sha1
b8e7da6f40ae8f552c116bf6c359b07c6533e159)`, `klt 0.10.11.dev670+ge2af956e0845`
(curated sky130 deck content hash
`sha256:28d58da2b06543bc7b11c9e282a11ce99c22a259236a17eb1c975c50dca3ee25`,
156 rules enforced) and OpenROAD `26Q3-1510-g6cb3f2b704`, on an 8-vCPU Linux
host with all three installed; 33 tests in 223 s with `--test-threads=2`:

| Test | Result |
|---|---|
| `routed.def`, the complete submission | every gate `pass` except `drc_clean`, `unverified` with `deck_missing` since no layout or deck is named; verdict `unverified`. `placement_legal` counts 7 instances, `nets_routed` 8 routed nets, `power_connected` 16 pins of 16 |
| `output.def`, the floorplan with no wiring and no supply nets | `nets_routed` `fail`, 8 `net_unrouted`; `power_connected` `fail`, 14 `power_pin_disconnected`; verdict `fail` |
| `u_inv0` placed on `u_dff0` | `placement_legal` `fail`, `overlap` on `u_inv0`, naming `u_dff0`; the wiring is untouched, so `nets_routed` still `pass` |
| `u_inv0` at x = 4500, off its site | `placement_legal` `fail`, `off_site`; `routed.def` byte-identical before and after the run and no file added beside it |
| `u_inv0` at x = 20000, outside the die; `u_inv0` unplaced | `placement_legal` `fail`, `outside_rows`; `unplaced` |
| the wiring of `n_5` removed | `nets_routed` `fail`, `net_unrouted` on `n_5`; 7 routed |
| `u_inv2/VPWR` removed from the `VPWR` net | `power_connected` `fail`, `power_pin_disconnected` on `u_inv2/VPWR`; 15 of 16 connected |
| `u_inv2 VPWR` added to the signal net `n_6` | `power_connected` `fail`, `power_pin_wrong_use` on `u_inv2/VPWR` |
| `layout/met1_crowded.gds`, two met1 runs 0.05 µm apart, with deck `sky130` | `drc_clean` `fail`, `drc_violation` on `met1.space.1` at `(1000 0)-(1050 1000)` DBU |
| `layout/met1_spaced.gds`, the same runs 0.35 µm apart | `drc_clean` `pass`; `rules_checked` 6, `layers_without_rules` 0, the deck hash above recorded |
| no layout, no deck, an absent layout, deck `nope`, no `klt`, a `klt` pin of `0.0`; no OpenROAD, an OpenROAD pin of `0.0` | `unverified`: `layout_missing`, `deck_missing`, `input_unreadable`, `tool_failed` quoting `unknown deck 'nope'`, `tool_missing`, `tool_version_mismatch`; never `pass` |
| clean submission | `inputs_unchanged`, `def_netlist_agree`, `equivalence` all `pass` |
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
| no `klt`; no `yosys`; a version that differs from its pin | `unverified`, `tool_missing` or `tool_version_mismatch`, never `pass` |
| reference DEF absent | `unverified`, `input_unreadable` |
| a latch in both netlists | `equivalence` `unverified`, `unsupported_sequential_cell` |

A change that only shows after a register, such as an inverter made a buffer
on a flop's output, came back `inconclusive` from `klt equiv` on this
fixture: its counterexample search starts from an all-zero state and its
simulation did not reproduce the trace. The checker reports that
`unverified`. The changed-logic fixture puts the change before a register,
where `klt equiv` returns a confirmed `counterexample`.
