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
checker of #97. [Remaining work](#remaining-work) lists what is still open.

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
changed its `ariadne_check` entry and timings. The baseline record was not
scored again after #127, nor with the content digest and `openroad` on the
checker's path together, until the flow ran once more on 2026-12-24 and its
result, the same DEF and netlist bytes, was scored once more in one pass with
the checker built from `main` at `e3126d3`, whose DEF reader takes `GCELLGRID`
(#130). That replaced its `ariadne_check` entry, its timings and its `wiring`
entry, which the first pass had read with 2,669 points unresolved, and added
the fields the scorer has written since #128; its OpenROAD and KLayout values
are the same (see [OpenROAD baseline](#openroad-baseline)). The same checker
ran on `ng45-bp_fe` and wrote the same report, byte for byte, so that record
was not rewritten. The other 12 layouts were
first scored with the scanner as it was before #127, so their DEFs, each
matching the SHA-256 in its record, were read once more on 2026-12-24 with the
corrected `layout_stats.py` alone, on the host and without LEF or Verilog.
Only the `wiring` entry of each record was replaced: that lowered the two via
counts on six of them, and changed no wirelength and no unrouted count.
One of those 12 records, `ng45-black_parrot`, was also written by an earlier
state of `score.py` than the other 11: its `openroad.clock` entry has no
`file_time_unit_ns`, the Liberty time unit in ns that the current script
records. Nothing reads that field, and the record was not scored again.

## Summary

**Consistent with the paper.**

- Routed wirelength on all 14 layouts: within 0.013 % of Table 3 (0.0025 % or
  less on Nangate45), against a tolerance of 0.05 %.
- Cell area on the eight layouts whose library the pinned flow holds: all seven
  Nangate45 layouts within 0.00021 %, and `asap7-swerv_wrapper` within
  0.0005 % once its DEF is read in the unit its coordinates are counted in.
- No max-transition or max-capacitance violator on any Nangate45 layout, where
  Table 3 reports none.
- Setup slack within 0.05 ns on `bp_fe` and `ariane136`; hold slack within
  0.05 ns on `bp_fe`, `bp_be`, `black_parrot` and `ariane133`.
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

**Could not be checked.**

- DRC on both nodes: the flow's KLayout deck still has not been run to the end.
- Logical equivalence against the input netlist: the input netlist is not
  released.
- Timing, power and the electrical checks on ASAP7: the flow's Liberty has no
  timing for the registers these layouts use, and six of the seven layouts use
  macro models the flow does not hold ([ASAP7](#asap7)).

## How the layouts were scored

| Item | Pinned value |
|---|---|
| Container | `openroad/orfs@sha256:bb7f3169…`, created 2026-08-24 |
| OpenROAD | `26Q3-1510-g6cb3f2b704` (includes OpenSTA and OpenRCX) |
| KLayout | 0.30.7 |
| OpenROAD-flow-scripts in the image | tree identical to `205191eb` (2026-08-24), inferred from 351 file hashes |
| Constraints | the flow's own file for each design, with Table 3's clock period where the file states another |
| Liberty | Nangate45 typical only, no derating |
| Parasitics | OpenRCX, `rcx_patterns.rules`, coupling model 101 |
| Power | 0.2 activity, 0.5 duty on the inputs |
| Electrical limits | the Liberty `max_transition` and `max_capacitance` of each cell |

Every tool that reads a download runs in a container with no network, no
capabilities, a read-only root filesystem, two CPUs and no credentials.
Nothing under `solver/` was opened. The commands are in the
[README](../../scripts/agentic-eda/README.md). OpenROAD takes 54 s on
`bp_be` and up to 400 s on `ariane136`, per constraints file, on a shared
worker; the text measures take under a minute per layout. On 2026-12-24
scoring `ng45-bp_fe` took 38 s in OpenROAD and 4.8 s in `ariadne-check`.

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
`asap7-swerv_wrapper` could not be timed, so its record holds no period read
back from the tool.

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
are unverified on all seven, and DRC and logical equivalence as on
Nangate45.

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
paper's 44888) and that no signal net is unrouted. Two results are open:

- *Placement.* `check_placement` flags 5,830 cells under "blocked layers" and
  nothing else. None of them lies inside a macro as the flow's LEF sizes it,
  and the block holds no placement blockage, so the cause is not established
  and this is recorded as measured, not as a verdict.
- *Timing.* The layout's registers are `DFFASRHQNx1_ASAP7_75t_R`, `_L` and
  `_SL` (13,986 cells) and one `DFFLQNx1_ASAP7_75t_R`. The flow's three NLDM Liberty files hold 42 cells each and
  none of these; its CCS sequential library is the fast corner only, and the
  design's configuration selects CCS. With no timing for its registers,
  OpenROAD times no path through them, so setup, hold, power and the
  electrical checks are unverified. The missing input is a typical-corner
  Liberty with timing for these cells.

**The other six layouts** use macros the flow holds no LEF or Liberty for:
`bp_fe` (`fakeram7_512x64`, `64x7`, `64x96`), `bp_be` (`512x64`, `64x15`,
`64x96`), `bp_multi` (`256x96`, `32x64`, `512x64`, `64x15`, `64x7`, `64x96`),
`black_parrot` (`256x95`, `512x64`, `64x15`, `64x7`, `64x96`), and
`ariane133` and `ariane136` (`256x16`). Nothing beyond the text measures can
be scored on them until that library is released.

A routed point may carry a third value, `( x y ext )`: 1,816,926 of the
3,070,466 routed points of `asap7-black_parrot` and 2,204 of the 3,062,772 of
`asap7-swerv_wrapper` do; the other twelve layouts write none. Until the
scanner read them (#116) it skipped every such point, which left the first
layout at 0 mm and the second 0.06 % low. The third value is the wire's
extension past the point and is not part of the length. A routed layout whose
wire the scanner cannot read is now `unverified` with the reason instead of a
length of 0.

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
| `ariadne-check`, the checker of this repository | unverified at `def_netlist_agree`: the checker's DEF reader refuses `+ SHAPE STRIPE` in a `SPECIALNETS` wire of the released DEF |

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
([`ariadne_check`](agentic-eda/scores/ng45-bp_fe.json)). Before #97 it
reported every gate `unverified` because the cell LEF declares version 5.6,
which the LEF reader refused. Since #97 the reader reads that version, the
library-level `SPACING` block and the macro statement orders the platform
writes, and the record holds a run from 2026-12-24 with the checker built
from the tree that closes #97. The checker was built again on 2026-12-24 from
`main` at `e3126d3`, whose DEF reader takes `GCELLGRID` (#130), and ran on the
same two files: it wrote the same report, byte for byte, because the released
DEF has no `GCELLGRID` statement, so the record keeps its `ariadne_check`
entry. The LEF files read. The checker stops one statement later, in the DEF:
every check that reads the submitted DEF reports `expected ( at bytes
2113661..2113662`, the `+ SHAPE STRIPE` of the first `SPECIALNETS` wire
(#113). The other gates are `unverified` because
`klt` did not run, the request names no DRC deck, and the release has no
input netlist or reference floorplan. `placement_legal` used to stop
earlier, with `tool_missing`: the scorer ran the checker without the flow's
`env.sh`, so `openroad` was not on its path. It sources it now, the entry
records OpenROAD `26Q3-1510-g6cb3f2b704`, and the gate stops at the same DEF
statement as the other checks.

**The text comparison stays for now.** The checker's `def_netlist_agree`
gate has not yet returned a verdict on this layout, so replacing the only
comparison that runs would leave the row above unmeasured. Once the DEF
reads, the gate's `instances` and `connectivity` checks cover the instance
and net comparisons; `connectivity` compares the endpoints each net joins,
where the text comparison requires the same net names. Two things the text
comparison reports are not in that gate: the direction of each DEF pin
against the Verilog port, and the module name against the `DESIGN`. The
checker's `ports` check compares the input netlist with the submitted one,
in `inputs_unchanged`. The comparison can give way once the gate reads this
layout and those two checks have a home.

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

## OpenROAD baseline

The flow in the pinned image ran `bp_fe_top` on Nangate45 (`make`, two
CPUs, 1739 s for the whole flow; re-run on 2026-12-24 in 1734 s, in 2367 s on
a loaded worker and in 3339 s while three other designs of the same flow ran
beside it on the same worker, each with a byte-identical DEF and Verilog) and
its result was scored with the same scripts
([`baseline-ng45-bp_fe.json`](agentic-eda/scores/baseline-ng45-bp_fe.json)).

The record is the score of the last of those runs' DEF and netlist, written
on 2026-12-24 by `score.py --source baseline` in one pass, with the scripts
and the checker of `e3126d3`. Until then its `wiring` entry was the first
pass's: the flow, re-run in the pinned image for #127 so that the record
could be scored again, stopped twice at `clock_tree_synthesis` with
`illegal instruction`. That entry came from a scanner that left 2,669 points
of this routing unresolved and measured 1579.5 mm of signal wire. The
current scanner, which #116, #127 and #131 changed after that pass, resolves
every point and measures 1639.8 mm, 3.8 % more, all of it on metal3, metal5
and metal6; the two via counts are the same, 306,171 and 282,189. The DEF
and the netlist carry the SHA-256 the record has always named. Everything
else is what the earlier runs wrote, apart from the timings and the fields
the scorer has written since #128: `openroad.clock`, the clocks of each
timing mode and `inputs.def.recounted`.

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
violators. The scorer still disagrees with the flow's own report by 0.27 ns
of setup slack on this baseline, so the timing numbers above carry that
calibration gap. No baseline was run for the other designs.

The repository's checker reports every gate `unverified` on this baseline
too. Its LEF files read. With the checker of #97, every check that reads the
DEF stopped at the `GCELLGRID` statements of the header, which that reader
did not take (`unsupported DEF statement at bytes 95638..95647`). The reader
of `e3126d3` takes both, and the 15 via definitions after them, and stops at
`NONDEFAULTRULES`, the section that names the layout's one non-default rule,
`CTS_NDR_0`, with a width and a spacing per layer: every check that reads
the DEF reports `unsupported DEF statement at bytes 98211..98226`. The
released layout has neither statement and stops at `+ SHAPE STRIPE` in its
`SPECIALNETS` (#113). The other gates are `unverified` for the reasons they
are on that layout. The max-fanout check is `unverified` here too: no fanout
limit is loaded, and the two violator counts above are against limits the
tool confirms it applied.

### The digest of the merged GDS

The `klayout` entry of a record identifies the file that the flow's merge
wrote. In the two `bp_fe` records it is `merged_gds.content_sha256`, the
SHA-256 of that GDS with the two dates of every `BGNLIB` and `BGNSTR` record
set to zero: KLayout 0.30.7 puts the time of writing into those records, and
the flow's `do-gds-merged` ends with a plain `write`, which saves them. Until
2026-12-24 the entry was `merged_gds_sha256`, the SHA-256 of the file's
bytes, which changed on every run while the layout did not. The twelve
records of the second pass still hold that older field, having been written
before the change landed; scoring them again writes the content digest.

What differs between two merges was read from the files. `ng45-bp_fe` was
merged five times on 2026-12-24, each in its own work directory. Every file
holds the same 3,459,889 records, of the same types and lengths in the same
order, and they differ in one `BGNLIB` and the 94 `BGNSTR` records alone,
there only in the time of day. So the five give one digest, `4ef703bf…`, and
the baseline's merged layout gives another, `e1adf5c2…`. Two records that
agree in this field hold the same merged layout; a difference in it is
anywhere but those dates: geometry, cell or library names, or the units.

## Remaining work

- DRC on both nodes. The flow's KLayout deck ran 85 minutes on the smallest
  design without finishing; each layout's merged GDS is in place for a deck
  that does.
- The timing calibration against the flow's own report (0.27 ns on the
  baseline above).
- Register-to-register slack on its own, which does not depend on the
  unreleased I/O delays; it would settle the four retimed designs.
- ASAP7: a typical-corner Liberty with timing for `DFFASRHQNx1_ASAP7_75t_*`,
  the macro models of the six other layouts, and the cause of the 5,830
  blocked-layer markers on `swerv_wrapper`.
- The OpenROAD baseline for the other six designs.
- `ariadne-check` reading the released Nangate45 DEF. It stops at
  `+ SHAPE STRIPE` in a `SPECIALNETS` wire (#113); the LEF side is done
  (#97) and the header's `GCELLGRID` is read (#130), so on the baseline DEF
  the reader now stops at `NONDEFAULTRULES`. Retire the text comparison in
  `layout_stats.py` once `def_netlist_agree` returns a verdict on that
  layout and its port-direction and module-name checks have a home. The 12
  layouts of the second pass were not run through the checker.
