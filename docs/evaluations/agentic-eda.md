# Agentic-EDA layouts scored with open tools

This records what open tools can confirm of the 14 routed layouts that
[Agentic-EDA](https://github.com/lamda-bbo/Agentic-EDA) released as `v1.0.0`
and reports in Table 3 of its paper. It is the evidence for issue #77. This
first pass scores `bp_fe` on both nodes. Of the other 12 layouts, the six on
ASAP7 have their DEF unit derived and their wirelength read at it
([DEF units on ASAP7](#def-units-on-asap7)); none is scored yet (see
[Remaining work](#remaining-work)).

Everything here was measured on 2026-12-23 with the scripts in
[`scripts/agentic-eda/`](../../scripts/agentic-eda/README.md) and regenerated
on 2026-12-24, after the scorer's violator count and DEF unit were corrected;
the raw results are under [`agentic-eda/`](agentic-eda/). The layouts
themselves are not committed. The `ng45-bp_fe` record was then scored once
more on 2026-12-24 with the checker of #97 (see [`ng45-bp_fe`](#ng45-bp_fe));
apart from its `ariadne_check` entry, its timings and the digest of the merged
GDS, that run wrote the same values. Both Nangate45 records were then scored
again once the digest of the merged GDS was taken over the content instead of
the bytes (see [the digest of the merged GDS](#the-digest-of-the-merged-gds)).
That changed their `klayout` entries and timings, nothing else in
`ng45-bp_fe`, and in the baseline also its `ariadne_check` entry, which had
not been run with the checker of #97. The wirelengths of `asap7-black_parrot`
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
scored again after #127 (see [OpenROAD baseline](#openroad-baseline)), nor
with the content digest and `openroad` on the checker's path together: it takes
the `ariadne_check` entry and timing from a run with `openroad` on the path,
and everything else from the run with the content digest, both on the same DEF
and netlist in the same image.

## Summary

**Consistent with the paper** for `ng45-bp_fe`: every Table 3 number that
could be measured falls within the stated tolerance. Routed wirelength and
cell area agree to four and six significant digits, power to within 1 %, and
setup and hold slack to within 0.04 ns. The placement is legal, no signal
net is unrouted, there are no max-transition or max-capacitance violators
against limits the tool confirms it applied, and the released DEF and Verilog
describe the same netlist. The max-fanout check is `unverified`: no fanout
limit is loaded.

**Consistent under one derived scale** for `asap7-bp_fe`: wirelength is
4.0005 times the paper's value in the microns the DEF declares, and the DEF's
site is four stock ASAP7 sites in each direction, so one declared micron is
0.25 µm. The placement sits on its grid, no net is unrouted, and the DEF and
Verilog agree. Nothing else on this node could be measured.

**Differed**: the paper's OpenROAD row for `bp_fe` is not reproduced by the
pinned OpenROAD-flow-scripts. Its own run meets 1.8 ns with 0.21 ns of setup
slack and no electrical violators, where the paper reports −1.138 ns, 768
max-transition and 144 max-capacitance violations. The paper's run used
another version and settings that are not released.

**Could not be checked**: DRC on both nodes (the open deck did not finish in
85 minutes on the smallest design), logical equivalence against the input
netlist (not released), and on ASAP7 timing, power, area and electrical
checks (the library the layout was built against is not released).

## How the layouts were scored

| Item | Pinned value |
|---|---|
| Container | `openroad/orfs@sha256:bb7f3169…`, created 2026-08-24 |
| OpenROAD | `26Q3-1510-g6cb3f2b704` (includes OpenSTA and OpenRCX) |
| KLayout | 0.30.7 |
| OpenROAD-flow-scripts in the image | tree identical to `205191eb` (2026-08-24), inferred from 351 file hashes |
| Constraints | the flow's `bp_fe_top/constraint.sdc`: 1.8 ns clock, 0.355 ns ideal clock latency, 20 % I/O delays |
| Liberty | Nangate45 typical only, no derating |
| Parasitics | OpenRCX, `rcx_patterns.rules`, coupling model 101 |
| Power | 0.2 activity, 0.5 duty on the inputs |
| Electrical limits | the Liberty `max_transition` and `max_capacitance` of each cell; no fanout limit is loaded |

Every tool that reads a download ran in a container with no network, no
capabilities, a read-only root filesystem, two CPUs and no credentials.
Nothing under `solver/` was opened. The commands are in the
[README](../../scripts/agentic-eda/README.md); on 2026-12-24 scoring
`ng45-bp_fe` took 38 s in OpenROAD and 4.8 s in `ariadne-check` on a shared
worker.

Conditions the paper names and whether this run matches them: typical
corner, yes; 0.2 switching activity, yes; coupled RC extraction, partly
(coupling capacitors are extracted, but the single-corner delay calculation
treats them as grounded); SI/OCV analysis with CPPR, no (one corner, no
variation tables). Timing is therefore reported twice: under the
constraints file as written, with an ideal clock, and again with the clock
tree in the layout propagated. Table 3's numbers sit between the two.

### The digest of the merged GDS

The `klayout` entry of each Nangate45 record identifies the file that the
flow's merge wrote: `merged_gds.content_sha256` is the SHA-256 of that GDS
with the two dates of every `BGNLIB` and `BGNSTR` record set to zero.
KLayout 0.30.7 puts the time of writing into those records, and the flow's
`do-gds-merged` ends with a plain `write`, which saves them. Until 2026-12-24
the entry was `merged_gds_sha256`, the SHA-256 of the file's bytes, and it
changed on every run while the layout did not.

What differs between two merges was read from the files. `ng45-bp_fe` was
merged five times on 2026-12-24, each in its own work directory. Every file
holds the same 3,459,889 records, of the same types and lengths in the same
order, and they differ in one `BGNLIB` and the 94 `BGNSTR` records alone,
there only in the time of day. So the five give one digest, `4ef703bf…`, and
the baseline's merged layout gives another, `e1adf5c2…`. Two records that
agree in this field hold the same merged layout; a difference in it is
anywhere but those dates: geometry, cell or library names, or the units.

## Digests

All 28 layout files (14 DEF and 14 Verilog) match on every check: the
compressed and unpacked SHA-256 and sizes in `manifest.json`, the release's
`SHA256SUMS` and `SHA256SUMS.raw`, and the digests GitHub holds for each
release asset ([`digests.json`](agentic-eda/digests.json), 224 checks). The
four other release assets, including the paper PDF, match GitHub's digests.

## Inputs

| Node | Designs with a flow configuration | In the image |
|---|---|---|
| Nangate45 | all 7 | yes |
| ASAP7 | `swerv_wrapper` only | yes |

[`inputs.json`](agentic-eda/inputs.json) records each design's resolved
settings with the SHA-256 of its RTL, constraints and macro models.

- **Commit.** The image holds OpenROAD-flow-scripts at `205191eb`, and its
  `bp_fe_top` configuration (die 800 × 600 µm, clock 1.8 ns) is the one the
  released DEF and the paper's period match. The issue cites master at
  `80323dca` (2026-12-23), where the same design has no fixed die, a core
  utilization of 50 % and a 1.62 ns clock. That configuration does not match
  the release, so the image's was used.
- **Clock periods.** For `bp_fe`, `bp_be` and `swerv_wrapper` the image's
  constraints match Table 3 (1.8, 2.6 and 2.0 ns). For the other four they do
  not: the image says 6.0, 3.4, 3.0 and 6 ns where Table 3 says 2.0, 0.8,
  4.0 and 3.0 ns for `black_parrot`, `bp_multi`, `ariane133` and `ariane136`.
- **Not recoverable.** The synthesized input netlist, the initial floorplan,
  the constraints and the flow revision the authors ran, and on ASAP7 the
  LEF, Liberty and rules for `fakeram7_512x64`, `fakeram7_64x7` and
  `fakeram7_64x96`.

## `ng45-bp_fe`

Against Table 3 ("ours"):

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

The tolerances are in [`comparison.json`](agentic-eda/comparison.json).
Worst negative slack and total negative slack are 0 for setup and hold in
both clock modes. The paper's area is the instance area without the 3424
tap cells; OpenROAD's `report_design_area`, which includes them, prints
205629 µm².

**Electrical checks.** A violator count is the number of violator rows in the
tool's report. A report with k violators has k + 3 non-blank lines (a title,
a column heading and a rule), so the line count the scorer used until
2026-12-23 would have read three too many. The tool writes nothing both for
a check that finds no violator and for one that has no limit to compare
against, so an empty report is now a result only when `report_check_types
-verbose` names a pin the tool compared with a limit. Here it compares
`_43614_/ZN` with a 0.2 ns slew limit and `_36065_/ZN` with a 16.02 fF
capacitance limit, both met. No fanout limit is loaded, because the Nangate45
library states none and the flow's constraints set none: the earlier
`max_fanout: 0` was not a result, and the check is `unverified`.
`scripts/agentic-eda/forced_violations.py` proves both paths: it routes a
five-gate Nangate45 design in the pinned image and scores it under limits
the design cannot meet, and the scorer returns the 2 max-transition,
2 max-capacitance and 1 max-fanout violator its netlist gives, with the
fanout check `unverified` under the plain constraints.

Gates Table 3 has no column for:

| Gate | Result |
|---|---|
| Placement (`check_placement`) | 0 violations; every standard-cell origin is on a row and a site step |
| Routing | 0 unrouted of 30,148 signal nets; 300,064 vias |
| DEF against Verilog | same 23,853 logical instances with the same masters, same 2,511 signal ports and directions, same 30,148 nets and connections; the DEF adds 3424 `TAPCELL_X1`; 44 concatenated macro bus pins checked bit by bit |
| Logical equivalence with the input netlist | unverified: the input netlist is not released |
| `ariadne-check`, the checker of this repository | unverified at `def_netlist_agree`: the checker's DEF reader refuses `+ SHAPE STRIPE` in a `SPECIALNETS` wire of the released DEF |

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

The checker landed on `main` while this pass ran, so it was also run on the
same two files in the same container
([`ariadne_check`](agentic-eda/scores/ng45-bp_fe.json)). Before #97 it
reported every gate `unverified` because the cell LEF declares version 5.6,
which the LEF reader refused. Since #97 the reader reads that version, the
library-level `SPACING` block and the macro statement orders the platform
writes, and the record holds a run from 2026-12-24 with the checker built
from the tree that closes #97. The LEF files read. The checker stops one
statement later, in the DEF: every check that reads the submitted DEF
reports `expected ( at bytes 2113661..2113662`, the `+ SHAPE STRIPE` of the
first `SPECIALNETS` wire (#113). The other gates are `unverified` because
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

Details: 27,277 instances of 88 masters (11 macros), 1398 rows, wirelength
245.3 / 347.5 / 189.9 / 292.7 / 330.7 mm on metal2 to metal6, power 25.5 mW
sequential, 18.7 mW combinational, 4.7 mW clock and 64.4 mW macro. One input
port of the constraints file (`icache_id_i[0]`) does not exist in the
layout, and one endpoint is unconstrained ([`ng45-bp_fe.json`](agentic-eda/scores/ng45-bp_fe.json)).

A re-synthesized netlist cannot stand in for the golden one: the flow's own
synthesis of `bp_fe_top` in this image names all 4391 of its sequential
cells differently from the released netlist, so no register correspondence
exists to prove against. The paper's equivalence claim is therefore
unconfirmed, not contradicted.

## `asap7-bp_fe`

| Metric | Table 3 | Measured | Verdict |
|---|---|---|---|
| Routed wirelength | 359.5 mm | 359.55 mm at 0.25 µm per declared micron; 1438.18 mm as declared | consistent at the derived scale |
| Placement | | all 20,489 origins on the row and site grid; sizes and overlaps not checked | partly measured |
| Routing | | 0 unrouted of 22,393 signal nets | measured |
| DEF against Verilog | | same 20,489 instances, 2,511 ports, 22,393 nets and connections; 33 bus pins checked | measured |
| Cell area | 15471 µm² | | unverified |
| Setup / hold slack | 0.816 / 0.042 ns | | unverified |
| Power | 23.87 mW | | unverified |
| Max-transition / max-capacitance | 0 / 0 | | unverified |
| DRC violations | 0 | | unverified |

**Units.** The DEF declares 4000 database units per micron, but its 566 rows
sit on site `asap7sc7p5t` with a step of 864 units and a pitch of 4320, a
site of 0.216 × 1.080 µm as declared: four times the stock ASAP7 site of
0.054 × 0.270 µm in each direction, and every instance sits on a multiple of
it. A site that spans a whole number of stock sites in both directions means
the DEF declares every length that number of times too large, so one
declared micron is 0.25 µm here. `compare.py` derives this from each score's
`layout.sites` (`step_um`, `row_pitch_um` and the LEF's site sizes), and
leaves the wirelength `unverified` with the reason for any other shape: a
ratio that differs in the two directions, is not a whole number, or rests on
a score that records no site. The die is then 192.8 × 155.0 µm, not 771 ×
620. The metal grid is not the stock one (36 nm pitch on M2 and M3 against
40 and 48 nm), so the stock DRC deck cannot be assumed to apply.

### DEF units on ASAP7

The factor is derived per layout, since each layout could sit on another
site. All seven are on `asap7sc7p5t` (stock 0.054 × 0.270 µm) at 4000 units
per micron with a step of 864 and a pitch of 4320, so each declares a
0.216 × 1.080 µm site and gets the same answer by its own measurement:

| Layout | Rows | Stock sites per DEF site | One declared micron | Wirelength at it | Table 3 | Gap |
|---|---|---|---|---|---|---|
| `asap7-bp_fe` | 566 | 4 × 4 | 0.25 µm | 359.55 mm | 359.5 mm | 0.01 % |
| `asap7-bp_be` | 604 | 4 × 4 | 0.25 µm | 557.55 mm | 557.5 mm | 0.01 % |
| `asap7-swerv_wrapper` | 1092 | 4 × 4 | 0.25 µm | 906.76 mm | 906.8 mm | 0.004 % |
| `asap7-black_parrot` | 976 | 4 × 4 | 0.25 µm | 922.21 mm | 922.2 mm | 0.001 % |
| `asap7-bp_multi` | 948 | 4 × 4 | 0.25 µm | 808.58 mm | 808.6 mm | 0.002 % |
| `asap7-ariane133` | 1024 | 4 × 4 | 0.25 µm | 995.25 mm | 995.2 mm | 0.005 % |
| `asap7-ariane136` | 1002 | 4 × 4 | 0.25 µm | 1016.22 mm | 1016.2 mm | 0.002 % |

Measured on 2026-12-24 with `score.py --structure-only`, which reads the DEF
and the platform LEF and runs no tool, then `compare.py`; the six scores
other than `asap7-bp_fe` are not committed. All seven wirelengths agree with
Table 3 within the 0.05 % tolerance.

A routed point may carry a third value, `( x y ext )`: 1,816,926 of the
3,070,466 routed points of `asap7-black_parrot` and 2,204 of the 3,062,772 of
`asap7-swerv_wrapper` do. Until the scanner read them (#116) it skipped every
such point, which left the first layout at 0 mm and the second at 906.23 mm,
0.06 % outside the tolerance. Both were read again after the correction, and
the corrected scanner, run over all fourteen released DEFs in the pinned
image, reads the other five the same. The third value is the wire's
extension past the point and is not part of the length. A routed layout
whose wire the scanner cannot read is now `unverified` with the reason
instead of a length of 0.

**What blocks the rest.** The pinned platform has no LEF or Liberty for the
three macros, and no configuration for `bp_fe`. The 163 standard-cell masters
the layout uses sum to 2603.9 µm² at stock sizes, which leaves 12,867 µm² of
the paper's area for 11 macros; whether that is right cannot be checked.

## OpenROAD baseline

The flow in the pinned image ran `bp_fe_top` on Nangate45 (`make`, two
CPUs, 1739 s for the whole flow; re-run on 2026-12-24 in 1734 s and again in
2367 s on a loaded worker, each with a byte-identical DEF and Verilog) and
its result was scored with the same scripts
([`baseline-ng45-bp_fe.json`](agentic-eda/scores/baseline-ng45-bp_fe.json)).

The record's two via counts were read with the scanner as it was before
#127, which counts a net's closing `;` as a via. It was not scored again:
the baseline's DEF is not committed, and the flow, re-run in the pinned
image for #127, stopped twice at `clock_tree_synthesis` with
`illegal instruction`.

| Metric | Table 3, OpenROAD row | Pinned flow, this scorer | Pinned flow, its own report |
|---|---|---|---|
| Setup slack | −1.138 ns | 0.207 ns | −0.06 ns worst, TNS −1.87 ns |
| Hold slack | −0.062 ns | 0.080 ns | |
| Power | 129.37 mW | 146.0 mW | 142 mW |
| Cell area, no tap or filler cells | 211032 µm² | 217757 µm² | |
| Routed wirelength | 1738.1 mm | 1579.5 mm | |
| Max-transition violations | 768 | 0 | |
| Max-capacitance violations | 144 | 0 | |

The repository's checker reports every gate `unverified` on this baseline
too, here with the checker of #97. Its LEF files read, and every check that
reads the DEF stops earlier than on the released layout, at the `GCELLGRID`
statement of the header, which that checker's reader does not take
(`unsupported DEF statement at bytes 95638..95647`). The max-fanout check is `unverified`
here too: no fanout limit is loaded, and the two violator counts above are
against limits the tool confirms it applied.

The paper's OpenROAD numbers are not reproduced. The pinned flow closes
timing where the paper's run does not, with fewer wires and no electrical
violators.

**The scorer is not yet calibrated on timing.** On this same baseline the
flow's own final report finds a setup violation that this scorer does not
see. The clock tree is about 30 % faster per stage when the DEF is re-read
and re-extracted here (0.0225 ns against 0.03 ns for the first clock
buffer), so the two parasitic models differ. Changing the coupling model
made no difference. Which model the paper's sign-off used is not known, so
the timing agreement above is a consistency check, not a confirmation.

## Remaining work

- Score the other 12 layouts with the same commands; the six on ASAP7 have
  so far only the structure run behind the table above. The constraints for
  four Nangate45 designs have to come from Table 3's periods, since the
  image's differ.
- Find a DRC that finishes: a deck restricted to the routing metals, or a
  longer budget. Until then "zero DRC" is unconfirmed on both nodes.
- Establish the ASAP7 macro models before reporting anything beyond the
  structural checks on that node.
- Let `ariadne-check` read the released Nangate45 DEF. It stops at
  `+ SHAPE STRIPE` in a `SPECIALNETS` wire (#113); the LEF side is done
  (#97). Retire the text comparison in `layout_stats.py` once
  `def_netlist_agree` returns a verdict on that layout and its
  port-direction and module-name checks have a home.

## Out-of-scope notes

- The issue's curator notes describe master at `80323dca` as matching the
  released die and clock; that holds for the image's tree, not for that
  commit (see [Inputs](#inputs)).
