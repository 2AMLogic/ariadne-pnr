# The checker

`ariadne-check` judges a finished place-and-route submission against the
design inputs it came from, whatever tool made the submission. It is the
command, report and first three gates of #78 (#80). The layout gates and the
metrics (#81, #82) extend the same report.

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
| `submission.def`, `submission.netlist` | `submission_def`, `submission_netlist` |

Every file is recorded in the report under `inputs` by role, by the path the
request names and by the SHA-256 of its content.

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

The nine metrics of #82 are reserved the same way: each is listed with its
unit, status `unverified` and a `null` value.

A tool whose reported version does not start with the `version` the request
pins leaves every gate that needs it `unverified`. The report records each
tool's binary name, reported version and pin under `tools`.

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
- **Everything reserved above:** routing, placement legality, power, DRC,
  timing, power and signal integrity.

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
