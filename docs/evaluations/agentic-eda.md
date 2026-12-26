# Agentic-EDA layouts scored with open tools

This records what open tools can confirm of the 14 routed layouts that
[Agentic-EDA](https://github.com/lamda-bbo/Agentic-EDA) released as `v1.0.0`
and reports in Table 3 of its paper. It is the evidence for issue #77. The two
`bp_fe` layouts were scored on 2026-12-23; the other 12 on 2026-12-24, in the
same container with the same conditions; the `ng45-bp_fe` record was then
scored once more on 2026-12-24 with the checker of #97 (see
[`ng45-bp_fe`](#ng45-bp_fe)); apart from its `ariadne_check` entry, its
timings and the digest of the merged GDS, that run wrote the same values. Both
Nangate45 records were then scored again once the digest of the merged GDS was
taken over the content instead of the bytes (see
[the digest of the merged GDS](#the-digest-of-the-merged-gds)). That changed
their `klayout` entries and timings, nothing else in `ng45-bp_fe`, and in the
baseline also its `ariadne_check` entry, which had not been run with the
checker of #97. On 2026-12-26 `ng45-bp_fe` was scored once more for #113,
with the checker built from `main` at `4eacdaf`, whose DEF reader takes
`+ SHAPE` (see [`ng45-bp_fe`](#ng45-bp_fe)); apart from its `ariadne_check`
entry and its timings, that run wrote the same values. [Remaining
work](#remaining-work) lists what is still open.

On 2026-12-24 the eight layouts whose models the flow holds were scored
once more for #140. `score.tcl` now times the register-to-register paths of
every session on their own ([Register to
register](#register-to-register)); `score.py` can time a layout through a
SPEF as the flow's own report does, and runs a second, partial DRC deck
([DRC](#drc)); and its ASAP7 Liberty list is the flow's whole typical-corner
set, which holds the registers ([ASAP7](#asap7)). The seven Nangate45
layouts were timed under both parasitic paths; the table under
[Nangate45](#nangate45) keeps the reading compared so far and
[Timed as the flow times](#timed-as-the-flow-times) gives the other.

Everything here was measured with the scripts in
[`scripts/agentic-eda/`](../../scripts/agentic-eda/README.md); the raw results
are under [`agentic-eda/`](agentic-eda/). The layouts themselves are not
committed.

The wirelengths of `asap7-black_parrot`
and `asap7-swerv_wrapper` in [DEF units on ASAP7](#def-units-on-asap7) were
read once more on 2026-12-24, after the scanner was taught the third value a
routed point may carry (#116). The `ng45-bp_fe` and `asap7-bp_fe` records
were then scored once more, after the scanner stopped counting a net's
closing `;` as a via and started counting a net without a wire statement as
unrouted (#127). That changed the two via counts of `ng45-bp_fe`, added
`points_with_an_extension` to both records and changed the timings of
`ng45-bp_fe`, nothing else (see [`ng45-bp_fe`](#ng45-bp_fe)). Once the scorer
put `openroad` on the checker's path, `ng45-bp_fe` was scored again, which
changed its `ariadne_check` entry and timings. The baseline record
(see [OpenROAD baseline](#openroad-baseline)) takes its `ariadne_check` entry
from a run of the checker built from `main` at `e3126d3`, whose DEF reader
takes `GCELLGRID` (#130), its `klayout` entry from an earlier run and its
OpenROAD entry from the run of the pass for #140, all on a DEF and netlist of
the same bytes. The same checker ran on
`ng45-bp_fe` and wrote the same report, byte for byte, so that record kept its
`ariadne_check` entry until the run for #113, which is the one it holds now.
The other 12 layouts were
first scored with the scanner as it was before #127, so their DEFs, each
matching the SHA-256 in its record, were read once more on 2026-12-24 with the
corrected `layout_stats.py` alone, on the host and without LEF or Verilog.
Only the `wiring` entry of each record was replaced: that lowered the two via
counts on six of them, and changed no wirelength and no unrouted count.
One of those 12 records, `ng45-black_parrot`, was also written by an earlier
state of `score.py` than the other 11: its `openroad.clock` entry has no
`file_time_unit_ns`, the Liberty time unit in ns that the current script
records until the pass for #140 scored it again.

## Summary

**Consistent with the paper.**

- Routed wirelength on all 14 layouts: within 0.013 % of Table 3 (0.0025 % or
  less on Nangate45), against a tolerance of 0.05 %.
- Cell area on the eight layouts whose library the pinned flow holds: all seven
  Nangate45 layouts within 0.00021 %, and `asap7-swerv_wrapper` within
  0.0005 % once its DEF is read in the unit its coordinates are counted in.
- No max-transition or max-capacitance violator on any Nangate45 layout read
  in memory, where Table 3 reports none.
- Setup slack within 0.05 ns on `bp_fe` and `ariane136`; hold slack within
  0.05 ns on `bp_fe`, `bp_be`, `black_parrot` and `ariane133`. Timing in
  these two lists is read in memory; the last item under *Differed* gives
  the reading through a SPEF.
- Every standard cell of every layout stands on a row origin and a site step;
  no signal net is unrouted; the DEF and the Verilog of every layout name the
  same instances, ports and connections.

**Differed.**

- Power on six of the seven Nangate45 layouts: 13 % to 23 % below Table 3 on
  `bp_be`, `swerv_wrapper`, `black_parrot` and `bp_multi`, and 11 % to 13 %
  above it on `ariane133` and `ariane136`. `bp_fe` agrees within 1 %.
- Setup slack on five Nangate45 layouts, by 0.05 ns to 0.77 ns. On four of them
  the paper's clock period differs from the flow's constraints file, so the
  slack depends on I/O delays the authors did not release;
  [Clock period](#clock-period) gives both readings.
- Hold slack below zero with the clock tree propagated on four Nangate45
  layouts (`swerv_wrapper` −0.107 ns, `bp_multi` −0.026 ns, `ariane133`
  −0.020 ns, `ariane136` −0.026 ns) where Table 3 reports 0.021 ns to 0.091 ns.
- The paper's OpenROAD row for `bp_fe`, as before ([OpenROAD baseline](#openroad-baseline)).
- Read [as the flow times](#timed-as-the-flow-times), through a SPEF, which is
  the paper's own method: `swerv_wrapper`, `bp_multi` setup and `ariane136`
  hold come within 0.05 ns of Table 3 where the reading above missed them,
  `bp_fe` and `ariane136` setup and `bp_multi` hold leave it, and five
  layouts show one to four max-capacitance violators where Table 3 reports
  none.

**Could not be checked.**

- DRC on both nodes: the flow's KLayout deck still has not been run to the
  end. A deck of the tech LEF's minimum width and spacing found no violation
  on the seven Nangate45 layouts and nothing else was checked; on ASAP7 no
  deck ran ([DRC](#drc)).
- Logical equivalence against the input netlist: the input netlist is not
  released.
- Timing, power and the electrical checks on six ASAP7 layouts: they use
  macro models the flow does not hold ([ASAP7](#asap7)).

## How the layouts were scored

| Item | Pinned value |
|---|---|
| Container | `openroad/orfs@sha256:bb7f3169…`, created 2026-08-24 |
| OpenROAD | `26Q3-1510-g6cb3f2b704` (includes OpenSTA and OpenRCX) |
| KLayout | 0.30.7 |
| OpenROAD-flow-scripts in the image | tree identical to `205191eb` (2026-08-24), inferred from 351 file hashes |
| Constraints | the flow's own file for each design, with Table 3's clock period where the file states another |
| Liberty | Nangate45 typical only, no derating; on ASAP7 the flow's typical-corner NLDM set, 15 files, no derating |
| Parasitics | OpenRCX, `rcx_patterns.rules`; timing on the extraction held in memory, coupling model 101, and again as the flow's own report: written to a SPEF and read back, coupling model 10 |
| DRC | KLayout 0.30.7 on the merged GDS: the flow's deck, or a deck of the tech LEF's minimum width and spacing |
| Power | 0.2 activity, 0.5 duty on the inputs |
| Electrical limits | the Liberty `max_transition` and `max_capacitance` of each cell |

Every tool that reads a download runs in a container with no network, no
capabilities, a read-only root filesystem, two CPUs and no credentials.
Nothing under `solver/` was opened. The commands are in the
[README](../../scripts/agentic-eda/README.md). OpenROAD takes 54 s on
`bp_be` and up to 400 s on `ariane136`, per constraints file, on a shared
worker; the text measures take under a minute per layout. On 2026-12-26
scoring `ng45-bp_fe` took 34 s in OpenROAD and 11.6 s in `ariadne-check`,
which then read the whole DEF; the run of 2026-12-24, on which it stopped at
the first `SPECIALNETS` wire, took 4.8 s in the checker.

Conditions the paper names and whether this run matches them: typical
corner, yes; 0.2 switching activity, yes; coupled RC extraction, partly
(coupling capacitors are extracted, but the single-corner delay calculation
treats them as grounded); SI/OCV analysis with CPPR, no (one corner, no
variation tables). Timing is therefore reported twice: under the constraints
as written, with an ideal clock, and again with the clock tree in the layout
propagated. The number compared with Table 3 is the propagated one.

### Clock period

Table 3 states the clock period each layout was timed at. For five layouts the
flow's constraints file states another, and the authors' files are not
released:

| Layout | Table 3 | The flow's file |
|---|---|---|
| `ng45-bp_multi` | 0.8 ns | 3.4 ns |
| `ng45-black_parrot` | 2.0 ns | 6.0 ns |
| `ng45-ariane133` | 4.0 ns | 3.0 ns |
| `ng45-ariane136` | 3.0 ns | 6 ns |
| `asap7-swerv_wrapper` | 2.0 ns | 1600 ps |

The scorer copies the flow's file out of the image and rewrites the copy; the
flow's own file is never touched, and each score names every file it read with
a SHA-256. Where OpenROAD timed the layout, the score also records the period
the tool held, which matches Table 3 on the four Nangate45 layouts.
`asap7-swerv_wrapper` is timed since its record holds the period read back
from the tool, 2.0 ns.

The I/O delays are the open question. Two of these files state them as
numbers written for the longer clock: `bp_multi` an input delay of 1.275 ns,
which is beyond the 0.8 ns period, and `black_parrot` one of 3.42 ns. So each
of the four Nangate45 layouts is timed under two files, each in its own
OpenROAD session (reading a second file into a session leaves the first
behind: on `bp_be`, the flow's file read again after another file and a
propagated-clock stage gave a worst setup slack of 0.604 ns where the same
session had given 0.614 ns on first reading it):

- **period only**: the period replaced, every delay kept as the flow has it;
- **scaled**: the period replaced and the stated delays multiplied by the ratio
  of the periods, which is what the files that derive them from the period do.

This report compares the **scaled** file with Table 3, because it is the
consistent set, and gives the other beside it. `ariane133`'s file derives its
I/O delays from the period, so its two files differ only in the clock latency.

| Layout | Setup, scaled | Setup, period only | Hold, scaled | Hold, period only |
|---|---|---|---|---|
| `bp_multi` | −0.194 (−0.359) | −1.282 (−1.086) | −0.026 (0.038) | −0.002 (0.038) |
| `black_parrot` | 0.202 (0.208) | −2.481 (−2.072) | 0.038 (0.060) | 0.026 (0.060) |
| `ariane133` | 0.224 (−0.210) | 0.180 (−0.210) | −0.020 (0.079) | −0.020 (0.079) |
| `ariane136` | 0.784 (0.783) | 0.501 (0.783) | −0.026 (0.083) | −0.309 (0.083) |

Slack in ns, propagated, with the ideal-clock value in brackets. Under the
period-only file `black_parrot`'s worst path is `reset_i` into a register,
which cannot meet a 2.0 ns clock with a 3.42 ns input delay; under the scaled
file it meets it with 0.20 ns. `bp_multi`'s worst setup path is
register to register under the scaled file, so its negative slack does not
depend on the I/O delays.

### Register to register

A path from a register's clock pin to a register's data pin carries no input
or output delay, so its slack stands on its own. `score.tcl` now times those
paths in every session (`reg2reg` in each timing stage) with `report_checks
-from [all_registers -clock_pins] -to [all_registers -data_pins]`, because
`report_worst_slack` selects no paths. OpenSTA names the memory macros among
the registers, and in this version the pin set includes the asynchronous set
and reset pins: on `swerv_wrapper` the worst such setup path is the recovery
check of an asynchronous reset (0.465 ns propagated; the worst data path is
1.421 ns). Each record names the path's report. The figure is the same under
both files of a retimed design, as it has to be.

| Layout | Period, ns | Setup, ideal | Setup, propagated | Hold, ideal | Hold, propagated |
|---|---|---|---|---|---|
| `bp_fe` | 1.8 | 0.180 | 0.329 | 0.082 | 0.058 |
| `bp_be` | 2.6 | 1.096 | 1.069 | 0.076 | 0.065 |
| `swerv_wrapper` | 2.0 | 0.294 | 0.465 | 0.080 | 0.012 |
| `bp_multi` | 0.8 | −0.359 | −0.194 | 0.038 | −0.002 |
| `black_parrot` | 2.0 | 0.481 | 0.612 | 0.060 | 0.038 |
| `ariane133` | 4.0 | 1.265 | 1.254 | 0.079 | −0.020 |
| `ariane136` | 3.0 | 0.783 | 0.980 | 0.083 | 0.059 |

Slack in ns under Table 3's period, the flow's file as rewritten above. On
the four retimed designs the worst such setup path is an ordinary data path.
This settles what the I/O delays can and cannot explain there:

- **`bp_multi`** fails its 0.8 ns clock on a register-to-register path, by
  0.194 ns with the clock tree propagated and 0.359 ns with an ideal clock.
  Table 3's −0.254 ns has its sign and is 0.06 ns away. The unreleased I/O
  delays change nothing here.
- **`black_parrot`** meets 2.0 ns register to register with 0.612 ns
  propagated (0.481 ns ideal). Its worst path under the scaled file, 0.202
  ns, starts at an input port, so the delays set the figure that is compared
  with the paper's 0.428 ns.
- **`ariane133`** meets 4.0 ns register to register with 1.254 ns propagated
  and 1.265 ns ideal. Its negative ideal-clock slack, −0.210 ns, is on an
  input path.
- **`ariane136`** meets 3.0 ns register to register with 0.980 ns propagated
  and 0.783 ns ideal; its worst path under the period-only file, 0.501 ns, is
  an I/O path. Its worst register-to-register hold path ends at a memory
  macro's data pin.

On three of the four, then, the registers have slack to spare at the paper's
clock and the shortfall against Table 3 is on the I/O paths. `bp_multi` is
the exception: there the paper's clock is missed inside the logic.

## Digests

All 28 layout files (14 DEF and 14 Verilog) match on every check: the
compressed and unpacked SHA-256 and sizes in `manifest.json`, the release's
`SHA256SUMS` and `SHA256SUMS.raw`, and the digests GitHub holds for each
release asset ([`digests.json`](agentic-eda/digests.json), 224 checks). The
four other release assets, including the paper PDF, match GitHub's digests.
The check was repeated on a second worker on 2026-12-24 with the same result.

## Inputs

| Node | Designs with a flow configuration | In the image |
|---|---|---|
| Nangate45 | all 7 | yes |
| ASAP7 | `swerv_wrapper` only | yes |

[`inputs.json`](agentic-eda/inputs.json) records each design's resolved
settings with the SHA-256 of its RTL, constraints and macro models.

- **Commit.** The image holds OpenROAD-flow-scripts at `205191eb`, whose
  `bp_fe_top` configuration (die 800 × 600 µm, clock 1.8 ns) is the one the
  released DEF and the paper's period match. The issue cites master at
  `80323dca` (2026-12-23), where the same design has no fixed die, a core
  utilization of 50 % and a 1.62 ns clock. That configuration does not match
  the release, so the image's was used.
- **Clock periods.** For `bp_fe`, `bp_be` and `swerv_wrapper` the image's
  Nangate45 constraints match Table 3 (1.8, 2.6 and 2.0 ns). The other four
  Nangate45 designs and `asap7-swerv_wrapper` do not; see
  [Clock period](#clock-period).
- **Not recoverable.** The synthesized input netlist, the initial floorplan,
  the constraints and the flow revision the authors ran, and on ASAP7 the
  LEF, Liberty and rules for most macros ([ASAP7](#asap7)).

## Nangate45

Table 3 ("ours") against the measurement. Setup and hold are the propagated
slack, with the ideal-clock value in brackets.

| Design | Wirelength, mm | Cell area, µm² | Power, mW | Setup, ns | Hold, ns | Max-transition / max-capacitance |
|---|---|---|---|---|---|---|
| `bp_fe` | 1406.0 / 1406.03 ✓ | 204718 / 204718.1 ✓ | 113.99 / 113.0 ✓ | 0.143 / 0.130 (0.180) ✓ | 0.089 / 0.058 (0.082) ✓ | 0 / 0 ✓ |
| `bp_be` | 2254.6 / 2254.56 ✓ | 238751 / 238751.5 ✓ | 116.09 / 101.0 ✗ | 0.054 / 0.819 (0.614) ✗ | 0.064 / 0.065 (0.076) ✓ | 0 / 0 ✓ |
| `swerv_wrapper` | 3068.7 / 3068.74 ✓ | 641835 / 641835.4 ✓ | 265.71 / 221.0 ✗ | 0.228 / 0.279 (0.294) ✗ | 0.051 / −0.107 (0.043) ✗ | 0 / 0 ✓ |
| `black_parrot` | 3458.1 / 3458.14 ✓ | 589058 / 589057.5 ✓ | 358.92 / 283.0 ✗ | 0.428 / 0.202 (0.208) ✗ | 0.079 / 0.038 (0.060) ✓ | 0 / 0 ✓ |
| `bp_multi` | 3020.0 / 3020.02 ✓ | 535729 / 535728.7 ✓ | 741.14 / 567.0 ✗ | −0.254 / −0.194 (−0.359) ✗ | 0.058 / −0.026 (0.038) ✗ | 0 / 0 ✓ |
| `ariane133` | 3922.7 / 3922.74 ✓ | 710033 / 710033.3 ✓ | 212.56 / 241.0 ✗ | 0.781 / 0.224 (−0.210) ✗ | 0.021 / −0.020 (0.079) ✓ | 0 / 0 ✓ |
| `ariane136` | 4012.7 / 4012.67 ✓ | 717189 / 717189.2 ✓ | 272.94 / 304.0 ✗ | 0.789 / 0.784 (0.783) ✓ | 0.091 / −0.026 (0.083) ✗ | 0 / 0 ✓ |

✓ is within the tolerance in [`comparison.json`](agentic-eda/comparison.json):
0.05 % for wirelength and area, 1 % for power, 0.05 ns for slack. The four
designs whose clock period was replaced are compared under the scaled file.

Gates Table 3 has no column for:

| Design | Instances | Signal nets | Unrouted | OpenROAD `check_placement` | DEF against Verilog |
|---|---|---|---|---|---|
| `bp_be` | 46,720 | 55,551 | 0 | 0 violations | same instances, ports and connections |
| `swerv_wrapper` | 98,890 | 109,057 | 0 | 0 violations | same |
| `black_parrot` | 139,817 | 159,222 | 0 | 0 violations | same |
| `bp_multi` | 109,571 | 125,313 | 0 | 0 violations | same |
| `ariane133` | 165,650 | 180,935 | 0 | 0 violations | same |
| `ariane136` | 162,681 | 177,257 | 0 | 0 violations | same |

The text check agrees with OpenROAD on the unrouted count for each. In every
layout each standard-cell origin is on a row and a site step.

Notes on the differences:

- **`bp_be`**: the worst setup path under the flow's file is an output path
  (`fe_cmd_o[80]`, 0.819 ns); the worst register-to-register path shown has
  1.069 ns. The paper's 0.054 ns would need a constraint the flow's file does
  not state.
- **`swerv_wrapper`**: the negative hold slack is on a removal check of an
  asynchronous reset (`swerv/dbg/dmcontrolff` into `dec/tlu/flush_lower_ff`);
  with an ideal clock the worst hold slack is 0.043 ns, within 0.05 ns of the
  paper's 0.051. Setup differs from Table 3 by 0.051 ns, just outside the
  tolerance.
- **`ariane133`**: with an ideal clock a setup path fails by 0.210 ns under
  either file; with the clock tree propagated the worst slack is 0.224 ns.
- **`ariane136`**: the paper's setup slack is reproduced to 0.005 ns. Hold
  differs: −0.026 ns propagated.

Power is not reproduced except on `bp_fe`. The open flow's figure is below
the paper's on four layouts and above it on two, under the same 0.2 input
activity, so the difference is not one scale factor. The paper names SI/OCV
analysis and coupled RC, which this run does not match.

## ASAP7

| Design | Wirelength, mm | Cell area, µm² | Instances | Signal nets | Unrouted | DEF against Verilog |
|---|---|---|---|---|---|---|
| `bp_fe` | 359.5 / 359.55 ✓ | unverified | 20,489 | 22,393 | 0 | same |
| `bp_be` | 557.5 / 557.55 ✓ | unverified | 44,392 | 46,268 | 0 | same |
| `swerv_wrapper` | 906.8 / 906.76 ✓ | 44888 / 44887.8 ✓ | 87,419 | 89,412 | 0 | same |
| `black_parrot` | 922.2 / 922.21 ✓ | unverified | 125,041 | 127,206 | 0 | same |
| `bp_multi` | 808.6 / 808.58 ✓ | unverified | 85,399 | 87,793 | 0 | same |
| `ariane133` | 995.2 / 995.25 ✓ | unverified | 154,241 | 159,794 | 0 | same |
| `ariane136` | 1016.2 / 1016.22 ✓ | unverified | 135,172 | 139,777 | 0 | same |

Wirelength is the DEF's own sum divided by four, Table 3 against the
measurement; see [Units](#units). Timing, power and the electrical checks
are unverified on the six layouts other than `swerv_wrapper`, whose macros
the flow does not hold; DRC and logical equivalence are as on Nangate45.

### Units

The released DEFs declare 4000 database units per micron but count in
16000ths. Three facts of the layouts themselves agree on that. The site
step is 864 units, which is the stock 0.054 µm site the tech LEF declares
only at 16000 per micron. The via cuts are 288, 384 and 512 units square,
which at 16000 per micron are 18, 24 and 32 nm, sizes for a 7 nm process,
where the declared unit would make them 72, 96 and 128 nm. Table 3's
wirelength is the DEF's declared sum divided by four on every layout, within
0.02 %. The standard cells are stock-sized, so the die
of `asap7-swerv_wrapper` is 297 × 297 µm, not 1188 × 1188 µm. OpenROAD refuses
a DEF whose unit is finer than the LEF's (1000 per micron for ASAP7), so
`score.py --recount` has `rescale_def.py` write a copy divided by 16 in every
coordinate. The DEF states some wire centrelines in half-units, which no unit
OpenROAD accepts carries, so those are rounded half up by at most half a
written unit: 72,161 of 3.1 million wiring integers in `swerv_wrapper`, and
2,194 of its supply-grid integers. The copy's record counts them; the
released file is never modified.

**`swerv_wrapper`** is the one ASAP7 layout whose macro models the flow
holds: the design carries LEF and Liberty for `fakeram7_2048x39`,
`fakeram7_256x34` and `fakeram7_64x21` beside its configuration. Read through
the re-counted copy, OpenROAD confirms the cell area (44887.8 µm² against the
paper's 44888) and that no signal net is unrouted. Timing, power and
the electrical checks are measured since the scorer loads the flow's whole
typical-corner Liberty set. One result is open:

- *Placement.* `check_placement` flags 5,830 cells under "blocked layers" and
  nothing else. None of them lies inside a macro as the flow's LEF sizes it,
  the DEF declares no blockage, obstruction or region, and each origin is on
  a row and a site step, so none of those is the cause. Read from the tool's
  own report and the DEF, the 5,830 are all placed standard cells of nine
  masters, spread over 734 rows from one side of the die to the other:
  5,582 of the 13,986 `DFFASRHQNx1` registers, 115 of the 492 `FAx1` full
  adders and 133 of the 396 `ICGx1` to `ICGx5` clock gates. No other master
  is marked, and in the cell LEFs these are the masters whose pins reach
  above M1, onto M2. What picks 40 % of the registers and 22 % of the full
  adders is not established: neither the orientation, nor the row, nor the
  site index changes the fraction, so the cause is narrowed to the masters'
  M2 pins and something the check reads in the routing or the netlist. This
  is recorded as measured, not as a verdict.
- *Timing.* The layout's registers are `DFFASRHQNx1_ASAP7_75t_R`, `_L` and
  `_SL` (13,986 cells) and one `DFFLQNx1_ASAP7_75t_R`. An earlier pass
  found no timing for them because the scorer loaded three of the fifteen
  typical-corner NLDM Liberty files the flow holds, the AO group alone (42
  cells each). The flow's `TC_NLDM_LIB_FILES` has five groups for each of
  the three VT tags, and the SEQ group
  (`asap7sc7p5t_SEQ_{RVT,LVT,SLVT}_TT_nldm_220123.lib`, 33 cells each) holds
  every one of these registers. The design's own configuration selects the
  CCS model, whose sequential library in the image is the fast corner only;
  the paper's condition is the typical corner, so the scorer now loads the
  flow's typical-corner NLDM set. Timing, power and the electrical checks
  on this layout, in ns under Table 3's period (the flow's file is written
  in picoseconds and states no I/O delay, so it has the one rewrite): setup
  0.912 propagated and 0.907 ideal, hold 0.005 propagated and 0.035 ideal,
  register to register the same figures, and no negative slack; the worst
  setup path starts at an input port. Table 3 has 0.693 and 0.034: hold
  agrees within 0.05 ns and setup differs by 0.22 ns. Power is 43.0 mW
  against 53.19 mW (19 % below) at the same 0.2 input activity; there is no
  max-transition and no max-capacitance violator, as Table 3 reports. The
  flow's file leaves 533 input ports and 610 output ports without a delay,
  92 register pins unclocked and 545 endpoints unconstrained. The tool
  reports this library in picoseconds, which `score.tcl` now scales to
  nanoseconds (`time-scale`); unscaled, the same slacks read 912 and 5.

**The other six layouts** use macros for which the flow holds neither LEF
nor Liberty. The platform carries models for `fakeram7_128x64`, `2048x39`,
`256x256`, `256x32`, `256x34`, `64x21`, `64x25`, `64x256` and `64x28`, and
six `fakeram_` names without the 7 (`256x128`, `256x64`, `32x46`, `512x8`,
`64x20`, `64x22`); none of the layouts' macros is among them, so each is
accounted for by name:

| Layout | Macros the flow does not hold |
|---|---|
| `bp_fe` | `fakeram7_512x64`, `fakeram7_64x7`, `fakeram7_64x96` |
| `bp_be` | `fakeram7_512x64`, `fakeram7_64x15`, `fakeram7_64x96` |
| `bp_multi` | `fakeram7_256x96`, `fakeram7_32x64`, `fakeram7_512x64`, `fakeram7_64x15`, `fakeram7_64x7`, `fakeram7_64x96` |
| `black_parrot` | `fakeram7_256x95`, `fakeram7_512x64`, `fakeram7_64x15`, `fakeram7_64x7`, `fakeram7_64x96` |
| `ariane133` | `fakeram7_256x16` |
| `ariane136` | `fakeram7_256x16` |

An abstract cannot stand in for a missing model: a LEF needs the macro's
size and pin geometry, and the release carries neither. Nothing beyond the
text measures can be scored on them until that library is released.

A routed point may carry a third value, `( x y ext )`: 1,816,926 of the
3,070,466 routed points of `asap7-black_parrot` and 2,204 of the 3,062,772 of
`asap7-swerv_wrapper` do; the other twelve layouts write none. Until the
scanner read them (#116) it skipped every such point, which left the first
layout at 0 mm and the second 0.06 % low. The third value is the wire's
extension past the point and is not part of the length. A routed layout whose
wire the scanner cannot read is now `unverified` with the reason instead of a
length of 0.

## DRC

Table 3 reports no DRC violation on any of its rows. Two KLayout decks were
brought to the seven Nangate45 layouts' merged GDS; neither gives the count
the paper means, and neither is taken to. On ASAP7 nothing ran: the six
layouts without a flow configuration have no library GDS to merge into, and
on `asap7-swerv_wrapper` the merge did not succeed (below).

**The flow's own deck**, `drc/FreePDK45.lydrc` (383 lines), ran on the merged
GDS of `ng45-bp_fe` in batch mode on two CPUs under `timeout`:

```sh
klayout -b -z -rd in_gds=…/6_1_merged.gds -rd report_file=…/6_drc.lyrdb \
    -r platforms/nangate45/drc/FreePDK45.lydrc
```

It did not finish. KLayout names each statement of a deck as it starts it,
with the line it reads, so the run says where it stopped. In 5118 s (85
minutes) it named 85 statements, the last at 10:37Z, four and a half minutes
in: an `or` on the active layer, deck line 131 of 383, still among the
front-end rules. It named no other in the remaining 81 minutes, when the
limit ended it. A probe cut off after 240 s had stopped at the same
statement. No count comes from this deck; the ASAP7 deck was not run in
this pass.

**A deck of the tech LEF's minimum width and spacing** did finish on all
seven. `lef_deck.py` writes it for each platform from two of the flow's own
files, the tech LEF and the KLayout technology file that maps LEF layers to
GDS layers, and it holds no number of its own: on every routing layer,
nothing narrower than the LEF's `WIDTH` and nothing closer than the smallest
spacing the LEF states (`SPACING`, or the smallest entry of a
`SPACINGTABLE`); on every cut layer, that spacing alone. On Nangate45 that is
29 checks, metal1 to metal10 and via1 to via9. It leaves out everything else
the flow's deck holds: the front-end rules, via enclosure, min-area, the
manufacturing grid and the antenna checks, and the wider spacing a table
asks between wide wires or along a long parallel run; and because it merges
touching shapes before it measures, it cannot report two nets that touch.
Its zero is therefore **not** agreement with the paper's zero, and is not
read as one.

| Layout | Checks | Violations | KLayout, s |
|---|---|---|---|
| `ng45-bp_fe` | 29 | 0 | 47 |
| `ng45-bp_be` | 29 | 0 | 146 |
| `ng45-swerv_wrapper` | 29 | 0 | 308 |
| `ng45-bp_multi` | 29 | 0 | 309 |
| `ng45-black_parrot` | 29 | 0 | 421 |
| `ng45-ariane133` | 29 | 0 | 465 |
| `ng45-ariane136` | 29 | 0 | 377 |

The zero is trusted only because the deck finds violations that are
planted. `planted_violations.py` has KLayout in the same image write a GDS of
six boxes on `metal2` (13/0; the LEF's width and spacing 0.07 µm, database
unit 0.5 nm): one box 0.07 µm wide, one 0.06 µm wide, one pair of 0.07 µm
boxes 0.07 µm apart and one pair 0.06 µm apart. The deck reports two items
and no more, `metal2.width` 1 for the narrow box and `metal2.space` 1 for the
closer pair; the boxes at the LEF's limits are untouched. The control plants
nothing on any other layer.

```sh
scripts/agentic-eda/planted_violations.py --work DIR
```

**`asap7-swerv_wrapper` did not merge on this host.** The flow's merge
(`do-gds-merged`) failed with exit status 2: its GDS list holds the RVT
library alone, and KLayout reported 244 of the layout's LEF cells, of the LVT
and SLVT flavours, with no GDS there; it wrote the merged file with those
cells empty. The earlier
pass recorded the same merge with exit status 0 and a digest of the merged
file on the same image and inputs; that difference is not explained, and
the record now carries the failure. No deck ran on it.

What all this measures is the routing the router was held to. Whether the
layouts are clean against the deck the paper means is still not known.

## `ng45-bp_fe`

The first pass scored this layout in detail
([`ng45-bp_fe.json`](agentic-eda/scores/ng45-bp_fe.json)); later runs on
`main` re-scored it as the intro says.

| Metric | Table 3 | Measured | Verdict |
|---|---|---|---|
| Routed wirelength | 1406.0 mm | 1406.03 mm | consistent |
| Cell area, no tap cells | 204718 µm² | 204718.1 µm² | consistent |
| Power | 113.99 mW | 113.0 mW | within 1 % |
| Setup slack | 0.143 ns | 0.130 ns propagated, 0.180 ns ideal | within 0.05 ns |
| Hold slack | 0.089 ns | 0.058 ns propagated, 0.082 ns ideal | within 0.05 ns |
| Max-transition violations | 0 | 0 | consistent |
| Max-capacitance violations | 0 | 0 | consistent |
| DRC violations | 0 | not measured | unverified |

Worst negative slack and total negative slack are 0 for setup and hold in
both clock modes. The paper's area is the instance area without the 3424
tap cells; OpenROAD's `report_design_area`, which includes them, prints
205629 µm².

| Gate | Result |
|---|---|
| Placement (`check_placement`) | 0 violations; every standard-cell origin is on a row and a site step |
| Routing | 0 unrouted of 30,148 signal nets; 300,064 vias |
| DEF against Verilog | same 23,853 logical instances with the same masters, same 2,511 signal ports and directions, same 30,148 nets and connections; the DEF adds 3424 `TAPCELL_X1`; 44 concatenated macro bus pins checked bit by bit |
| Logical equivalence with the input netlist | unverified: the input netlist is not released |
| `ariadne-check`, the checker of this repository | `pass` on `def_netlist_agree`, `placement_legal`, `nets_routed` and `power_connected`; `unverified` on `inputs_unchanged`, `equivalence` and `drc_clean`, for want of an input netlist, a reference floorplan, `klt` and a deck (see below) |

Details: 27,277 instances of 88 masters (11 macros), 1398 rows, wirelength
245.3 / 347.5 / 189.9 / 292.7 / 330.7 mm on metal2 to metal6, power 25.5 mW
sequential, 18.7 mW combinational, 4.7 mW clock and 64.4 mW macro. One input
port of the constraints file (`icache_id_i[0]`) does not exist in the
layout, and one endpoint is unconstrained.

**Vias and unrouted nets** are counted from the DEF's text. Until #127 the
scanner took the `;` that ends a net entry for a via name, which added
20,628 signal and 2 special-net vias here and read 320,694 in all. It also
took a net for routed whenever anything followed its connections, and
OpenROAD writes `+ USE SIGNAL` on every one of the 30,148 entries here, so
the unrouted count could only be 0. A net is now unrouted when it joins two
pins or more and carries no wire statement (`ROUTED`, `FIXED`, `COVER` or
`NEW`); the 4,366 nets that join fewer are counted apart, as `score.tcl`
counts them. OpenROAD counts the same 4,366 apart and finds no unrouted
net either. Run over all fourteen released DEFs in the pinned image, the
corrected scanner reads the same via counts on seven, from 20,628 to
130,965 fewer signal vias on the other seven, and the same wirelength and
no unrouted net on all of them.

The checker also ran on the same two files in the same container
([`ariadne_check`](agentic-eda/scores/ng45-bp_fe.json)). The record holds
the run of 2026-12-26 for #113, with the checker built from `main` at
`4eacdaf`. Its DEF reader takes `+ SHAPE` in a `SPECIALNETS` wire, one of
the constructs of an OpenROAD routed design that `df4f1be` added (PR #172),
so the released DEF reads to its `END DESIGN` and no check reports a
refusal. Four gates pass:

| Gate | Checks | What the report counts |
|---|---|---|
| `def_netlist_agree` | `instances`, `connectivity` | each of the Verilog's 23,853 instances found in the DEF with its cell, 3,424 DEF components set apart as physical only; 30,148 DEF nets against 30,148 netlist nets |
| `placement_legal` | `check_placement` | 27,277 instances, by OpenROAD in the same container |
| `nets_routed` | `wired`, `def_geometry` | 25,782 nets with wiring and the 4,366 with one pin apart; the metal of 30,148 nets joins each net's pins and no other |
| `power_connected` | `pins`, `def_geometry` | 54,556 pins the LEF declares `POWER` or `GROUND`, each named by a net of that use; the metal of the 2 special nets joins their pins and no other |

The record keeps each check's status and findings, not its counts; the
counts are the report's, which the record identifies by its SHA-256. Two
more runs on 2026-12-26, one with a checker built from `49ce603`, wrote the
same report, byte for byte. Three gates stay `unverified`, each for an
input the release does not carry or the request does not name:
`inputs_unchanged` has no reference floorplan and no input netlist, so its
`die`, `ports`, `fixed_instances`, `sequential_cells` and `blockages`
checks report `input_unreadable`; `equivalence` reports `tool_missing`,
since `klt` did not run; and `drc_clean` reports `deck_missing`. The
verdict is therefore `unverified`, at exit status 3. The checker's own
metrics read the same cell area, 204718.122 µm², the `SIZE` of the 23,853
components with a signal pin, and the same routed wirelength,
1,406,034.89 µm over 25,782 nets, as the text scanner does. Its timing,
power and electrical metrics are `unverified`
(`sta_not_requested`): the request names no corner.

Earlier runs stopped earlier. Before #97 every gate was `unverified`
because the cell LEF declares version 5.6, which the LEF reader refused.
Since #97 the reader reads that version, the library-level `SPACING` block
and the macro statement orders the platform writes. On 2026-12-24 the
checker built from the tree that closes #97 and the checker built from
`main` at `e3126d3`, whose DEF reader takes `GCELLGRID` (#130), wrote the
same report, byte for byte, because the released DEF has no `GCELLGRID`
statement: the LEF files read, and every check that reads the submitted DEF
stopped at `expected ( at bytes 2113661..2113662`, the `+ SHAPE STRIPE` of
the first `SPECIALNETS` wire, which is what #113 filed. `placement_legal`
had stopped earlier still, with `tool_missing`: the scorer ran the checker
without the flow's `env.sh`, so `openroad` was not on its path. It sources
it now, and the entry records OpenROAD `26Q3-1510-g6cb3f2b704`.

**The text comparison stays for now.** The checker's `def_netlist_agree`
gate now reads this layout and passes: its `instances` and `connectivity`
checks cover the instance and net comparisons, and `connectivity` compares
the endpoints each net joins, where the text comparison requires the same
net names. Two things the text comparison reports are not in that gate: the
direction of each DEF pin against the Verilog port, and the module name
against the `DESIGN`. The checker's `ports` check compares the input
netlist with the submitted one, in `inputs_unchanged`, and the release has
no input netlist. The comparison can give way once those two checks have a
home.

A re-synthesized netlist cannot stand in for the golden one: the flow's own
synthesis of `bp_fe_top` in this image names all 4391 of its sequential
cells differently from the released netlist, so no register correspondence
exists to prove against. The paper's equivalence claim is therefore
unconfirmed, not contradicted.

The other 12 layouts were not run through `ariadne-check` in this pass; each
record says so.

## `asap7-bp_fe`

Wirelength 359.55 mm against the paper's 359.5 (consistent); every one of
the 20,489 instance origins is on the row and site grid; 0 unrouted of 22,393
signal nets; the DEF and the Verilog agree. Cell area, setup and hold slack,
power, the electrical checks and DRC are unverified for the reason given
under [ASAP7](#asap7): the flow holds no model for `fakeram7_512x64`,
`fakeram7_64x7` and `fakeram7_64x96`. The 163 standard-cell masters sum to
2603.9 µm² at stock sizes.

## The other baselines

The six other Nangate45 designs were run with the same flow in the same
image, four at a time on two CPUs each on a shared 16-core worker whose load
average was 18 to 63 over the hours, each given until 12:08Z. Each run is
`baseline.py`'s: the image's `flow/` copied to a writable directory, then

```sh
NUM_CORES=2 timeout -k 60 LIMIT make DESIGN_CONFIG=designs/nangate45/DESIGN/config.mk
```

inside `container.sh`, which writes each step's tool output under
`logs/nangate45/DESIGN/base/`. How far each got is read from those logs; the
flow names a step's log `<step>.tmp.log` until the step returns.

| Design | Started, UTC | Limit, s | Outcome |
|---|---|---|---|
| `bp_fe` | 10:11:59 | 6961 | finished in 3339 s; `6_final.def` and `6_final.v` written, scored above |
| `bp_be` | 10:12:36 | 6924 | finished in 4614 s; `6_final.def` and `6_final.v` written, scored below |
| `swerv_wrapper` | 10:13:17 | 6883 | cut off after 6883 s in `5_2_route` (detailed routing); the last step to end was `5_1_grt` (global routing), 4034 s after the start; the tool's last line: `elapsed time = 00:01:04, memory = 4617.04 (MB).` |
| `bp_multi` | 10:13:55 | 6845 | finished in 5590 s; `6_final.def` and `6_final.v` written, scored below |
| `black_parrot` | 11:08:14 | 3586 | cut off after 3586 s in `5_1_grt` (global routing); the flow's wrapper had closed that step's log when it was terminated, 3421 s after the start; the tool's last line: `[WARNING GRT-0246] No diode with LEF class CORE ANTENNACELL ` |
| `ariane133` | 11:29:51 | 2289 | cut off after 2289 s in `3_3_place_gp` (global placement); the flow's wrapper had closed that step's log when it was terminated, 2045 s after the start; the tool's last line: `0 | +0.0% | 0 | 0 | 0 | 169937` |
| `ariane136` | 11:47:29 | 1231 | cut off after 1231 s in `3_3_place_gp` (global placement); the flow's wrapper had closed that step's log when it was terminated, 1163 s after the start; the tool's last line: `0 | +0.0% | 0 | 0 | 0 | 174918` |

Of the six, `bp_be` and `bp_multi` finished; `swerv_wrapper` was cut off in
detailed routing, `black_parrot` in global routing, and `ariane133` and
`ariane136` in global placement. The two finished runs were scored like the
`bp_fe` baseline (`baseline-ng45-bp_be.json`, `baseline-ng45-bp_multi.json`);
Table 3's OpenROAD row against them, the last column being the flow's own
reading:

| Metric | Table 3, OpenROAD row | Pinned flow, in memory | Pinned flow, through the SPEF |
|---|---|---|---|
| **`bp_be`** | | | |
| Setup slack | −1.609 ns | 0.452 ns | 0.026 ns |
| Hold slack | 0.037 ns | 0.064 ns | 0.054 ns |
| Power | 136.05 mW | 111.0 mW | 137.0 mW |
| Cell area, no tap or filler cells | 250914 µm² | 240008 µm² | |
| Routed wirelength | 3155.3 mm | 2240.2 mm | |
| Max-transition violators | 66 | 0 | 0 |
| Max-capacitance violators | 166 | 0 | 131 |
| **`bp_multi`** | | | |
| Setup slack | −2.323 ns | 0.272 ns | −0.192 ns |
| Hold slack | −0.533 ns | 0.038 ns | 0.030 ns |
| Power | 828.27 mW | 155.0 mW | 166.0 mW |
| Cell area, no tap or filler cells | 550704 µm² | 502233 µm² | |
| Routed wirelength | 4374.1 mm | 3381.9 mm | |
| Max-transition violators | 14 | 0 | 0 |
| Max-capacitance violators | 12 | 0 | 110 |

On `bp_be`, through the SPEF, which is the flow's own reading, hold, power
and the order of magnitude of the max-capacitance violators agree with
Table 3 where the in-memory reading does not. On `bp_multi` nothing does:
the flow's own reading has setup −0.192 ns against −2.323 ns, hold 0.030 ns
against −0.533 ns and 110 violators against 12. In both the pinned flow
closes timing where the paper's run fails, on a smaller die of less wire.
A run that did not finish is a stated reason, not a measurement: no number
from it is compared with Table 3's OpenROAD row.

## OpenROAD baseline

The flow in the pinned image ran `bp_fe_top` on Nangate45 (`make`, two
CPUs, 1739 s for the whole flow; re-run on 2026-12-24 in 1734 s, in 2367 s on
a loaded worker and in 3339 s in the pass for #140, while three other designs
of the same flow ran beside it on the same worker, each with a byte-identical
DEF and Verilog) and its result was scored with the same scripts
([`baseline-ng45-bp_fe.json`](agentic-eda/scores/baseline-ng45-bp_fe.json)).

The record is the score of the last of those runs' DEF and netlist
(`5e4525a3…`, `ec347ab1…`, the SHA-256 the record has always named). Until
this run its `wiring` entry was the first pass's: the flow, re-run in the
pinned image for #127 so that the record could be scored again, stopped twice
at `clock_tree_synthesis` with `illegal instruction`, which the pass for #140
did not meet. That entry came from a scanner that left 2,669 points of this
routing unresolved and measured 1579.5 mm of signal wire. The current
scanner, which #116, #127 and #131 changed after that pass, resolves every
point, 4,615 of them carrying an extension, and measures 1639.8 mm, 3.8 %
more, all of it on metal3, metal5 and metal6; the two via counts are the same,
306,171 and 282,189. The timing, power and area did not move.

| Metric | Table 3, OpenROAD row | Pinned flow, this scorer | Pinned flow, its own report |
|---|---|---|---|
| Setup slack | −1.138 ns | 0.207 ns | −0.06 ns worst, TNS −1.87 ns |
| Hold slack | −0.062 ns | 0.080 ns | |
| Power | 129.37 mW | 146.0 mW | 142 mW |
| Cell area, no tap or filler cells | 211032 µm² | 217757 µm² | |
| Routed wirelength | 1738.1 mm | 1639.8 mm | |
| Max-transition violations | 768 | 0 | |
| Max-capacitance violations | 144 | 0 | |

The paper's OpenROAD numbers are not reproduced. The pinned flow closes
timing where the paper's run does not, with fewer wires and no electrical
violators. The timing numbers above are the scorer's, taken in memory; [the
calibration](#the-timing-calibration) gives the flow's own beside them.
The baselines for the other designs are in [The other
baselines](#the-other-baselines).

### The timing calibration

The gap of 0.27 ns is gone, and its cause is named: it is how the parasitics
reach the timer. The flow's own final report (`final_outputs.tcl`) extracts,
writes a SPEF, reads that SPEF back and times what it read. The scorer timed
the extraction as OpenRCX held it in memory. On the same DEF and Verilog
(byte-identical to the earlier baseline by SHA-256: `5e4525a3…`,
`ec347ab1…`), on this host in 3339 s:

| Parasitics given to OpenSTA | Setup, propagated | Setup TNS | Hold, propagated | Max-capacitance violators |
|---|---|---|---|---|
| extraction in memory, coupling model 101 | 0.207 | 0 | 0.080 | 0 |
| extraction in memory, coupling model 10 | 0.207 | 0 | 0.080 | 0 |
| written to a SPEF and read back, coupling model 101 | −0.063 | −1.837 | 0.088 | 112 |
| written to a SPEF and read back, coupling model 10 | −0.063 | −1.867 | 0.088 | 113 |
| the flow's own report, `6_report.json` | −0.063 | −1.867 | 0.088 | 113 |

Slack in ns. With `score.py --spef-round-trip --cc-model 10` the scorer
reproduces the flow's own numbers to six digits: setup −0.063453 against
−0.0634535, TNS −1.867452 against −1.86745, hold 0.087593 against
0.0875935, and the 113 violators. The coupling model alone was ruled out
first: passed to the extraction and timed in memory it changes nothing to
six digits, and through the SPEF it moves the worst slack by 0.0005 ns.
Compared and equal before that: the LEF, the Liberty, the constraints and
the clock mode (propagated both), and the inputs themselves. Power was left
apart: the flow reports it with its own input activity.

The `bp_be` baseline, run in the same pass, gives the second point. In
memory it reads 0.452 ns of setup, 0.064 ns of hold and no
max-capacitance violator; through the SPEF 0.025923 ns, 0.054492 ns and 131
violators, against the flow's own 0.0259235, 0.0544917 and 131. So the gap
is not a property of one layout: on setup it is 0.27 ns on `bp_fe` and
0.43 ns on `bp_be`, and on both it reads in the layout's favour. The other
Nangate45 layouts were therefore timed again as the flow times them; the
result is the next section.


The repository's checker reports every gate `unverified` on this baseline
too. Its LEF files read. With the checker of #97, every check that reads the
DEF stopped at the `GCELLGRID` statements of the header, which that reader
did not take (`unsupported DEF statement at bytes 95638..95647`). The
baseline record's `ariadne_check` entry is the run of 2026-12-24 with the
checker built from `main` at `e3126d3`: that reader takes both, and the 15
via definitions after them, and stops at `NONDEFAULTRULES`, the section that
names the layout's one non-default rule, `CTS_NDR_0`, with a width and a
spacing per layer, so every check that reads the DEF reports
`unsupported DEF statement at bytes 98211..98226`. `df4f1be` (PR #172) has
since taught the reader `NONDEFAULTRULES`, and the released layout reads to
its end with the checker of `4eacdaf`
([`ng45-bp_fe`](#ng45-bp_fe)); the baseline DEF has not been run through a
checker that has it, so where a later reader stops on it is not known. The
other gates are `unverified` for the reasons they are on that layout. The
max-fanout check is `unverified` here too: no fanout limit is loaded, and
the two violator counts above are against limits the tool confirms it
applied.

### Timed as the flow times

The seven Nangate45 layouts, and the two baselines, were scored again with
`score.py --spef-round-trip --cc-model 10`, the path that reproduces the
flow's own report, and nothing else changed; the records are under
[`flow-timing/`](agentic-eda/flow-timing/). Table 3 against the two
readings, propagated slack in ns, with the ideal-clock value in brackets:

| Layout | Setup, Table 3 | in memory | through the SPEF | Hold, Table 3 | in memory | through the SPEF | Max-capacitance violators, in memory / SPEF |
|---|---|---|---|---|---|---|---|
| `bp_fe` | 0.143 | 0.130 (0.180) | 0.080 (0.078) | 0.089 | 0.058 (0.082) | 0.110 (0.090) | 0 / 1 |
| `bp_be` | 0.054 | 0.819 (0.614) | 0.507 (0.447) | 0.064 | 0.065 (0.076) | 0.079 (0.076) | 0 / 3 |
| `swerv_wrapper` | 0.228 | 0.279 (0.294) | 0.232 (0.152) | 0.051 | −0.107 (0.043) | 0.049 (0.080) | 0 / 4 |
| `bp_multi` | −0.254 | −0.194 (−0.359) | −0.237 (−0.486) | 0.058 | −0.026 (0.038) | −0.130 (0.044) | 0 / 0 |
| `black_parrot` | 0.428 | 0.202 (0.208) | 0.251 (0.118) | 0.079 | 0.038 (0.060) | 0.077 (0.062) | 0 / 1 |
| `ariane133` | 0.781 | 0.224 (−0.210) | −0.295 (−0.674) | 0.021 | −0.020 (0.079) | 0.043 (0.081) | 0 / 0 |
| `ariane136` | 0.789 | 0.784 (0.783) | 0.668 (0.621) | 0.091 | −0.026 (0.083) | 0.109 (0.095) | 0 / 4 |

Neither reading reproduces Table 3 on every count, and they move in
different directions. Through the SPEF, `swerv_wrapper` setup and hold,
`bp_multi` setup and `ariane136` hold come within 0.05 ns of Table 3 where
the in-memory reading missed them (0.279 against 0.228, −0.107 against
0.051, −0.194 against −0.254 and −0.026 against 0.091 ns); `bp_fe` and
`ariane136` setup leave the tolerance they met in memory (0.080 against
0.143 and 0.668 against 0.789 ns); `ariane133` setup falls to −0.295 ns, on
an input path, and `bp_multi` hold to −0.130 ns. Max-capacitance violators
appear through the SPEF on five layouts, one to four each, where Table 3
reports none and the in-memory reading found none; max-transition stays at
0. Power reads 5 % to 18 % higher through the SPEF, which brings `bp_be`
within 3 % of Table 3 and leaves the others 10 % to 28 % apart. The
register-to-register figures of [the earlier table](#register-to-register)
are the in-memory ones.

`comparison.json` is still judged on the in-memory reading, which is what
the rest of this report quotes; the reading through the SPEF is given beside
it because it is the one the paper's flow used.

### The digest of the merged GDS

The `klayout` entry of a record identifies the file that the flow's merge
wrote. In the Nangate45 records, the seven layouts and the baseline, it is
`merged_gds.content_sha256`, the
SHA-256 of that GDS with the two dates of every `BGNLIB` and `BGNSTR` record
set to zero: KLayout 0.30.7 puts the time of writing into those records, and
the flow's `do-gds-merged` ends with a plain `write`, which saves them. Until
2026-12-24 the entry was `merged_gds_sha256`, the SHA-256 of the file's
bytes, which changed on every run while the layout did not. The pass for
#140 scored seven of the twelve records of the second pass again, the
Nangate45 ones, which writes the content digest; the six ASAP7 layouts
without a flow configuration were not scored again and still hold the older
field, and `asap7-swerv_wrapper`'s merge no longer succeeds ([DRC](#drc)),
so its record holds no digest.

What differs between two merges was read from the files. `ng45-bp_fe` was
merged five times on 2026-12-24, each in its own work directory. Every file
holds the same 3,459,889 records, of the same types and lengths in the same
order, and they differ in one `BGNLIB` and the 94 `BGNSTR` records alone,
there only in the time of day. So the five give one digest, `4ef703bf…`,
which the merge of the pass for #140 gave as well, and the baseline's merged
layout gives another, `e1adf5c2…`. Two records that
agree in this field hold the same merged layout; a difference in it is
anywhere but those dates: geometry, cell or library names, or the units.

## Remaining work

- DRC on both nodes. The flow's KLayout deck did not finish on the smallest
  design in 85 minutes, or again in this pass: it stops in one front-end
  statement. A deck of the tech LEF's minimum width and spacing is clean on
  the seven Nangate45 layouts and checks nothing else ([DRC](#drc)); each of
  their merged GDS is in place for a deck that does. No deck reached
  `asap7-swerv_wrapper`, whose merge no longer succeeds, and the six other
  ASAP7 layouts, without a flow configuration, have no library GDS to merge
  into.
- The timing reading. [Timed as the flow
  times](#timed-as-the-flow-times) reproduces the flow's own report but is
  not what `compare.py` judges; which reading the comparison should use is
  an open decision, and the paper's I/O delays stay unreleased either way.
- ASAP7: the macro models of the six other layouts, and the cause of the
  5,830 blocked-layer markers on `swerv_wrapper`, narrowed to the masters
  whose pins reach M2 but not found.
- The OpenROAD baseline for the designs whose flow run did not finish in
  this pass ([The other baselines](#the-other-baselines)).
- `ariadne-check` on the released layouts. It now reads the released
  Nangate45 `bp_fe` DEF to its end (#113, after the LEF side in #97, the
  header's `GCELLGRID` in #130 and `+ SHAPE` in PR #172) and passes four
  gates on it ([`ng45-bp_fe`](#ng45-bp_fe)); `inputs_unchanged` and
  `equivalence` wait on an input netlist, a reference floorplan and `klt`,
  and `drc_clean` on a deck. Retire the text comparison in
  `layout_stats.py` once its port-direction and module-name checks have a
  home. The 12 layouts of the second pass were not run through the checker,
  nor was the baseline DEF with a reader that takes `NONDEFAULTRULES`.
