# Counter pre-route chain on GF180MCU

Ariadne's eight pre-route commands took the committed 8-bit counter from a
mapped netlist to a placed, tapped, clock-buffered, filled and powered DEF on
the installed `gf180mcuD` seven-track, 5 V library. OpenROAD read every DEF,
`check_placement -verbose` passed on the placement, clock tree, filler and
power DEFs, `check_power_grid` passed on `VDD` and `VSS`, and `klt equiv`
proved `final.v` equivalent to the synthesized `netlist.v`.

Nothing here is routed, so this is no timing, DRC-clean or LVS result.

## Reproduce

Use Python 3.11 or newer, Cargo, Yosys with its matching ABC, `klt`, and Docker
for the OpenROAD image that [the manifest](../scripts/checker/manifest.json)
pins. Set `PDK_ROOT` to the directory containing the open_pdks installation of
`gf180mcuD` (default `~/.ciel`). From the repository root, run

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release
python3 scripts/checker/gf180_counter.py --work /tmp/ariadne-gf180 --bin "$PWD/target/release"
```

The runner verifies the revision in `gf180mcuD/SOURCES` and the hashes of the
three library files and `counter.v`, runs the installed LEF pair test, maps the
RTL with Yosys and runs the chain as [`chain.py`](../scripts/checker/chain.py)
does for [SKY130](pre-route-serv-sky130.md): twice, in two directories, with
every DEF, netlist and report compared byte for byte. It publishes
`<work>/counter/chain.json` only if every check above passes. Every PDK choice
is in
[`chain-gf180mcuD.json`](../scripts/checker/designs/counter/chain-gf180mcuD.json).

## Inputs and versions

Recorded on 2026-12-29 with an Ariadne release build of the change that added
this record, rustc 1.101.0, Yosys 0.67+post (`b8e7da6f40ae`),
`klt` 0.10.16.dev394+g486bb4ea5402 and OpenROAD `26Q3-1510-g6cb3f2b704` on
x86-64 Linux. The PDK was `gf180mcuD` at open_pdks
`f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`, library `gf180mcu_fd_sc_mcu7t5v0`
with the nominal technology LEF and typical `tt_025C_5v00` Liberty
(25 °C, 5.00 V).

| Input | SHA-256 |
|---|---|
| `techlef/gf180mcu_fd_sc_mcu7t5v0__nom.tlef` | `842b186318d53844561af4ec530b4e30d8ba519bcc58d512a363ef255acc7abd` |
| `lef/gf180mcu_fd_sc_mcu7t5v0.lef` | `47dadf84c21b20f558d043c36271632f07b1c2c2a595b118e2e1050ebb74349b` |
| `lib/gf180mcu_fd_sc_mcu7t5v0__tt_025C_5v00.lib` | `330aa9439255e3870ad7adfb987cd4d7bcfa7b6f9fb0cd0a712400e9bd80e38a` |
| `scripts/checker/designs/counter/counter.v` | `acce0a4651d7055514ba1f7fe3059a4b55f84b538bbf692d95d85a74d6a9fdf4` |

The first three paths are relative to
`gf180mcuD/libs.ref/gf180mcu_fd_sc_mcu7t5v0/`.

## Settings

| Stage | Choice |
|---|---|
| Floorplan | site `GF018hv5v_mcu_sc7`, 40 % utilization, aspect 1.0, 5 µm core margin |
| Pins | `Metal1` horizontal, `Metal2` vertical |
| Tap | `filltie`, `--max-distance 30000` (15 µm at 2,000 DBU/µm) |
| CTS | `clkbuf_4`, `clkbuf_8`, `clkbuf_12`; `Metal4` RC from the OpenROAD image's `gf180` `setRC.tcl`; buffer models at a 0.1439 ns input transition |
| Fill | `fill_1` to `fill_64`; no `fillcap` |
| Power | `VDD`/`VSS`; 0.6 µm `Metal1` rails; 1.6 µm `Metal4` and `Metal5` straps at a 27 µm pitch; vias from `Via1_GEN_HH` to `Via4_GEN_HH` |

- **Tap distance.** The PDK's librelane setting is `FP_TAPCELL_DIST 20`, but
  its DRC rules `DF.13_MV` and `DF.14_MV` allow 15 µm between a diffusion and a
  tap on this 5 V library. A 20 µm run had nine such violations.
  `ariadne-tap` measures along the row from a point to the tap's farther edge,
  so 15 µm is on the safe side of the rule.
- **Buffers.** At 15 µm the widest run between taps was 49 sites. The
  recorded run offered only `clkbuf_4`, `clkbuf_8` and `clkbuf_12` because
  `clkbuf_16` needs 50 sites. CTS now filters out candidates wider than
  every free run of their site when a narrower candidate fits.
  [Fix for #346 (PR #348)](https://github.com/2AMLogic/ariadne-pnr/pull/348)
- **Vias.** The technology LEF holds 56 fixed `VIA`s and 16
  `VIARULE ... GENERATE` rules. A request naming `Via1_HH` to `Via4_HH` wires
  the grid with one cut at each crossing, and `check_power_grid` passes both
  supplies. The request names rules instead so that each crossing gets as many
  cuts as its two wires hold.
- **Endcaps** are not inserted: no pre-route command does that.

## Results

| Stage | Measured result |
|---|---|
| Yosys mapping | 8 `dffq_1` flip-flops and 41 combinational cells, 1,242.48 µm². |
| `ariadne-init-floorplan` | 65.735 µm square die, 13 rows of 99 sites, 49 components, 21 pins, 61 nets. Row utilization 43.98 %. |
| `ariadne-place-pins` | All 21 ports over 468 slots. |
| `ariadne-tap` | 26 taps, two in each row. |
| `ariadne-place` | Seed 1, `overflow_reached` after 179 iterations, final overflow 0.0994. 75 placed cells, no violations. |
| `ariadne-cts` | One `clkbuf_12` driving all 8 flip-flop clock pins. |
| `ariadne-fill` | 88 fillers over 631 sites; no empty site. |
| `ariadne-power` | Per supply 7 rails, 4 straps, 46 vias, 165 pins reached. Vias are 1×3 cut arrays up to `Metal4` and 3×3 to `Metal5`. |
| `ariadne-verilog` | 50 instances written, 114 physical cells skipped. |
| `check_placement` | Passed on `4-place.def` to `7-power.def`. |
| `check_power_grid` | `VDD` passed, `VSS` passed. |
| `klt equiv` | `equivalent` (`yosys-sequential`, induction depth 4). |

`ariadne-power` reports `contact: unverified` for 276 pins: the `VNW` and
`VPW` well pins of the 138 cells that have them. They are bound to `VDD` and
`VSS` in `SPECIALNETS`, but they are drawn on well layers only, so neither this
stage nor `check_power_grid` verifies the well connection.

| DEF | Components | SHA-256 |
|---|---:|---|
| `1-floorplan.def` | 49 | `5f1e8d9155261bbcb464beed212e17a8bc4bfaea31870d341147dd134bf9bb18` |
| `2-pins.def` | 49 | `625d96b80dbdf3ee23423732c7bddffa2612f1834d3474abc0554d1b33f0e32b` |
| `3-tap.def` | 75 | `daa6f13412724a8605836662ca9ec1a189452df520b6ef29b6c444d7238b25aa` |
| `4-place.def` | 75 | `17b46d230ca0619076ba8eb66ad1d183d7023d1dda0616237659e18c57e2f20d` |
| `5-cts.def` | 76 | `7b852078ca21f77aba5a993ddeb50a62bd8daa30f5f7f4f500173d303d76a989` |
| `6-fill.def` | 164 | `1c12c3ccc3e4b4f738a67c1297ff5f8f6c8fc9712ee050d022f08ef8bad6144b` |
| `7-power.def` | 164 | `5642c50103224391e3f411c01b6e3e129324f8ad3291a9147c564a342e65a914` |

OpenROAD warns about `NOWIREEXTENSIONATPIN` on line 2 of the cell LEF at every
read and logs `INFO ODB-0388` for the `LEF58_EOLENCLOSURE` property of the four
via layers.

## DRC of the unrouted layout

This is a separate check, not part of the runner. With `merge.json` holding

```json
{"schema":"klt.place-and-route.request/1","engine":"openroad","hdl_toplevel":"counter",
 "pdk":{"cell_library":"gf180mcu_fd_sc_mcu7t5v0","corner":"tt_025C_5v00"},"output_dbu_um":0.0005}
```

beside a copy of `7-power.def` and `netlist.v`, run

```sh
PDK=gf180mcuD klt place-and-route --format json merge.json --from-def 7-power.def
klt drc .klt/place-and-route/counter_from_def.gds --engine klayout --pdk gf180mcuD \
  --deck gf180mcu --top counter --format json -o drc.json
```

The PDK's KLayout deck (KLayout 0.30.12) reported 30 violations, none of a via
or tap-distance rule:

| Rules | Count | Cause |
|---|---:|---|
| `M1.3`, `M2.3` (minimum area) | 10, 11 | The 21 pin squares, which have no wire yet. |
| `DCF.1b`, `PL.8`, `M1.4` to `M5.4`, `MT.3` (die density) | 8 | No dummy fill. |
| `DBU` | 1 | The merge was written at 0.0005 µm to keep the DEF coordinates exact. |

## Defects found

| Stage | Defect | Disposition |
|---|---|---|
| `ariadne-power` | `vias` took only fixed `VIA` names, so a cut array could not be sized to its crossing | added: a request may name a generate rule (`a_via_rule_gives_each_crossing_the_cut_array_that_fits_it` in `tests/power.rs`) |
| `ariadne-place` | With taps 15 µm apart the greedy legalizer filled the only runs wide enough for a flip-flop (29 sites) with narrow cells and failed | fixed: a further attempt takes the widest cells first (`a_wide_cell_that_comes_late_still_gets_the_only_run_that_holds_it` in `tests/legalize.rs`) |
| CTS request script | The Liberty and RC readers assumed SKY130 spellings | fixed in `cts.py` (`OtherLibraryStyle` in `test_cts.py`) |
| `ariadne-cts` | CTS could select a buffer too wide for every free run and then fail legalization | The run excluded `clkbuf_16`. [PR #348](https://github.com/2AMLogic/ariadne-pnr/pull/348) fixed [#346](https://github.com/2AMLogic/ariadne-pnr/issues/346). |

No regression test here needs a PDK file.

## LEF reader omissions

`lef_installed_pair` read all 229 macros from the cell LEF. It recorded 536
omitted statements, 75 in the technology LEF and 461 in the cell LEF.
Each count below applies to **each** keyword in its row.

| File | Context | Omitted keywords | Count each |
|---|---|---|---:|
| Technology | Library | `BUSBITCHARS`, `DIVIDERCHAR`, `PROPERTYDEFINITIONS`, `CLEARANCEMEASURE`, `USEMINSPACING` | 1 |
| Technology | Units | `CAPACITANCE`, `CURRENT`, `RESISTANCE` | 1 |
| Technology | Masterslice layer | `PROPERTY` | 2 |
| Technology | Routing layer | `MINWIDTH`, `SPACING` (the `RANGE` form), `DCCURRENTDENSITY`, `ACCURRENTDENSITY`, `CAPACITANCE`, `RESISTANCE`, `MINIMUMDENSITY`, `DENSITYCHECKWINDOW`, `DENSITYCHECKSTEP` | 5 |
| Technology | Cut layer | `PROPERTY`, `RESISTANCE`, `ACCURRENTDENSITY`, `DCCURRENTDENSITY` | 4 |
| Cells | Library | `NOWIREEXTENSIONATPIN`, `DIVIDERCHAR`, `BUSBITCHARS` | 1 |
| Cells | Macro pin | `SHAPE` | 458 |
