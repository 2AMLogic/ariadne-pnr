# Counter placement on GF180MCU

Ariadne floorplanned the committed 8-bit counter, placed its 21 signal pins
and legalized all 55 cells on the installed `gf180mcuD` seven-track library.
OpenROAD read the placed DEF and `check_placement -verbose` passed.
This run exposed no reader or placer defect.

## Reproduce

Use Python 3.9 or newer, Cargo, Yosys with its matching ABC, and OpenROAD on
`PATH`. Use the versions below to reproduce the cell counts and DEF hash.
Set `PDK_ROOT` to the directory containing the open_pdks installation
of `gf180mcuD` (default `~/.ciel`). From the repository root, run

```sh
CARGO_TARGET_DIR="$PWD/target" python3 scripts/checker/gf180_counter.py --work /tmp/ariadne-gf180
```

The command prints its fresh run directory. It verifies the revision in
`gf180mcuD/SOURCES` and the hashes of the three library files and
`counter.v`, then runs the installed LEF pair test. Yosys maps the RTL to
`netlist.v`. The three Ariadne commands write `floorplan.def`, `pinned.def`,
`placed.def` and their JSON reports. The run keeps `lef-pair.log`,
`synth.log` and `openroad.log`. It fails on an OpenROAD error or a missing
`ARIADNE CHECK_PLACEMENT passed` verdict, including when the Tcl check
reports a violation and exits zero.

## Inputs and versions

Recorded on 2026-12-29 using Ariadne at `c53248f` (release build, rustc
1.99.0), Yosys 0.33 (`2584903a060`, Ubuntu packages `yosys` and `yosys-abc`
both `0.33-5build2`) and OpenROAD `26Q4-5064-g53b84b1bfd` on x86-64 Linux.
The PDK was `gf180mcuD` at open_pdks `f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`.
The library was `gf180mcu_fd_sc_mcu7t5v0`, with nominal technology LEF and
typical `tt_025C_5v00` Liberty (25 °C, 5.00 V).

| Input | SHA-256 |
|---|---|
| `techlef/gf180mcu_fd_sc_mcu7t5v0__nom.tlef` | `842b186318d53844561af4ec530b4e30d8ba519bcc58d512a363ef255acc7abd` |
| `lef/gf180mcu_fd_sc_mcu7t5v0.lef` | `47dadf84c21b20f558d043c36271632f07b1c2c2a595b118e2e1050ebb74349b` |
| `lib/gf180mcu_fd_sc_mcu7t5v0__tt_025C_5v00.lib` | `330aa9439255e3870ad7adfb987cd4d7bcfa7b6f9fb0cd0a712400e9bd80e38a` |
| `scripts/checker/designs/counter/counter.v` | `acce0a4651d7055514ba1f7fe3059a4b55f84b538bbf692d95d85a74d6a9fdf4` |

The first three paths are relative to `gf180mcuD/libs.ref/gf180mcu_fd_sc_mcu7t5v0/`.
The runner reads the pins from the [checker manifest](../scripts/checker/manifest.json).

## Placement and OpenROAD results

| Stage | Measured result |
|---|---|
| Yosys mapping | 8 `dffq_1` flip-flops and 47 combinational cells, 16 cell types, 1,325.9008 µm² total. The mapper skipped 12 scan flip-flop variants with an unsupported scan-input expression. |
| `ariadne-init-floorplan` | 67.575 µm square die at 2,000 DBU/µm, 5 µm margin. 13 rows of 102 `GF018hv5v_mcu_sc7` sites (0.56 × 3.92 µm), 10 track statements, 55 components, 21 pins and 67 nets. Requested utilization 40%, actual row utilization 45.55%. |
| `ariadne-place-pins` | Assigned all 21 ports across 480 slots. `Metal1` has 5 pins on the left and 5 on the right. `Metal2` has 5 on the bottom and 6 on the top. `pins.json` gives each port's edge and coordinates in DBU. |
| `ariadne-place` | Default seed 1, `overflow_reached` after 198 iterations, final overflow 0.098895. The verifier found 55 placed cells and zero violations. |
| OpenROAD | Imported 55 components, 21 pins, 67 nets and 206 connections. The log contained `ARIADNE CHECK_PLACEMENT passed` and zero `[ERROR` lines. |

The placed DEF SHA-256 was `b17cf6cd37a860c88993e596a1fc050d1e1b39ad9121e95af345eb6db300a106`.
OpenROAD emitted one warning while reading line 2 of the cell LEF, before
opening the DEF.

```text
[WARNING ODB-0220] WARNING (LEFPARS-2008): NOWIREEXTENSIONATPIN statement is obsolete in version 5.6 or later.
The NOWIREEXTENSIONATPIN statement will be ignored. See file cells.lef at line 2.
```

It also logged `INFO ODB-0388` for the unsupported `LEF58_EOLENCLOSURE`
property on each of `Via1` through `Via4`.

A repeat with Yosys `0.67+post` (`b8e7da6f40ae`) mapped the same RTL to
49 cells. OpenROAD also accepted that placement, with the same LEF warning.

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
| Technology | Cut layer | `PROPERTY`, `ARRAYSPACING`, `RESISTANCE`, `ACCURRENTDENSITY`, `DCCURRENTDENSITY` | 4 |
| Cells | Library | `NOWIREEXTENSIONATPIN`, `DIVIDERCHAR`, `BUSBITCHARS` | 1 |
| Cells | Macro pin | `SHAPE` | 458 |
