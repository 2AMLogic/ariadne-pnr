# Agentic-EDA layout scoring

Scripts for scoring the layouts a place-and-route run releases: a DEF, a
Verilog netlist and, for comparison, the flow's own output. They were written
for the 14 layouts of Agentic-EDA `v1.0.0` (issue #77) and call OpenROAD,
OpenRCX, KLayout and OpenROAD-flow-scripts as external programs.

Every step that reads a downloaded file runs inside one pinned container
with no network and no credentials. Each metric is a number or an explicit
`unverified` entry naming the missing input.

## Steps

| Step | Script | Runs | Reads downloads |
|---|---|---|---|
| Download the release | `download.sh DIR` | host, network | no |
| Check digests, unpack | `verify_digests.py` | container | yes |
| Score one layout | `score.py` (calls `layout_stats.py`, `score.tcl`, KLayout) | container | yes |
| Run the repository's checker | `score.py --ariadne-check DIR` | container | yes |
| Measure only the text, for the DEF unit | `score.py --structure-only` | container | yes |
| Time a layout at the paper's clock period | `score.py --clock table3` (calls `constraints.py`) | host, then container | no |
| Re-count a DEF in the LEF's unit | `score.py --recount` (calls `rescale_def.py`) | container | yes |
| Record the flow's inputs | `orfs_inputs.py` | container | no |
| Compare with Table 3 | `compare.py` | host | no (JSON only) |
| Identify the flow commit | `orfs_tree_commit.py` | host, git | no |
| Test the parsers, the DEF unit, the two rewrites and the merged-GDS digest | `python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'` | host, `tclsh` | no (captured text) |
| Force a design to violate | `forced_violations.py --work DIR` | container | no |

```sh
WORK=/tmp/agentic-eda
scripts/agentic-eda/download.sh "$WORK/downloads"
scripts/agentic-eda/container.sh --ro "$WORK/downloads:/downloads" --ro "$PWD/scripts/agentic-eda:/scripts" \
    --rw "$WORK:/out" -- python3 /scripts/verify_digests.py --downloads /downloads --out /out \
    --pinned /scripts/release-v1.0.0.assets.json
RUSTFLAGS='-C target-feature=+crt-static' cargo build --release \
    --target x86_64-unknown-linux-gnu -p ariadne-pnr --bin ariadne-check
scripts/agentic-eda/score.py --work "$WORK" --recount \
    --results docs/evaluations/agentic-eda/scores \
    --ariadne-check "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release" \
    ng45-bp_fe asap7-bp_fe ng45-bp_be asap7-bp_be ng45-swerv_wrapper asap7-swerv_wrapper \
    ng45-black_parrot asap7-black_parrot ng45-bp_multi asap7-bp_multi \
    ng45-ariane133 asap7-ariane133 ng45-ariane136 asap7-ariane136
scripts/agentic-eda/compare.py --table3 docs/evaluations/agentic-eda/table3.json \
    --scores docs/evaluations/agentic-eda/scores --out docs/evaluations/agentic-eda/comparison.json \
    ng45-bp_fe asap7-bp_fe ng45-bp_be asap7-bp_be ng45-swerv_wrapper asap7-swerv_wrapper \
    ng45-black_parrot asap7-black_parrot ng45-bp_multi asap7-bp_multi \
    ng45-ariane133 asap7-ariane133 ng45-ariane136 asap7-ariane136
python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
scripts/agentic-eda/forced_violations.py --work "$WORK/forced"
```

A layout id is `<node>-<design>`: `ng45-` or `asap7-` followed by `bp_fe`,
`bp_be`, `swerv_wrapper`, `black_parrot`, `bp_multi`, `ariane133`, `ariane136`.

`score.py --structure-only` runs no tool: it records what `layout_stats.py`
reads from the DEF, LEF and Verilog text, which includes each layout's DEF
unit. `compare.py` accepts such a score and leaves the tool metrics
`unverified`.

## Clock period

Table 3 of the paper states the period each layout was timed at, and for
four Nangate45 designs and `asap7-swerv_wrapper` the flow's constraints file
states another. `score.py --clock table3`, the default for a released
layout, copies the flow's file out of the image and rewrites the copy
(`constraints.py`); the flow's own file is never touched. The record names
each file with its SHA-256, and `score.tcl` records the period OpenROAD
held, so a reader can see what every slack was computed against.

The authors' I/O delays are not released, so a layout is timed under two
files, each in its own OpenROAD session (reading a second one into a
session leaves the first behind):

| File | Clock period | Delays the file states as numbers |
|---|---|---|
| `table3-period` | Table 3 | kept as the flow has them |
| `table3-scaled` | Table 3 | multiplied by the ratio of Table 3's period to the flow's |

`table3-period` is the smaller edit, but a file written for a longer clock
can state an input delay beyond the new period, which no flow runs with.
`compare.py` therefore judges `table3-scaled` where it exists and keeps
the other beside it. A file that derives its delays from the period has
one rewrite. `--clock file` times a layout as the flow wrote it; a baseline
always is.

## A DEF counted in finer units than it declares

The released ASAP7 DEFs declare 4000 units per micron but count in
16000ths: their site is the stock 0.054 um site and their via cuts the
published 18, 24 and 32 nm only at 16000 per micron, and Table 3's
wirelength is a quarter of the declared one. `layout_stats.py` records the
site, `compare.py` derives the factor from it, and `score.py --recount`
has `rescale_def.py` write a copy in the LEF's own unit (1000 per micron,
the finest OpenROAD accepts for ASAP7), which OpenROAD then reads. The
copy divides every coordinate by 16. The DEF states some wire centrelines
in half-units, which no accepted unit carries; those are rounded half up,
by half a written unit at most, and the record counts them by section.
The script refuses anything else: a coordinate that does not divide, a
construct it does not know. The released file is never modified.

To calibrate the scorer against the flow itself, run the flow in the same
image on a writable copy of `flow/`, then score its result with
`score.py --source baseline`:

```sh
scripts/agentic-eda/container.sh --rw "$WORK/flow:/OpenROAD-flow-scripts/flow" -- bash -c \
    'source /OpenROAD-flow-scripts/env.sh && cd flow && NUM_CORES=2 \
     make DESIGN_CONFIG=designs/nangate45/bp_fe_top/config.mk'
# link results/<platform>/<design>/base/6_final.def and 6_final.v to
# $WORK/baseline/ng45-bp_fe/ with relative paths, which resolve in the
# container as well, then:
scripts/agentic-eda/score.py --work "$WORK" --source baseline ng45-bp_fe
```

## Container

`container.sh` runs one command in `openroad/orfs` at the digest pinned in
the script (override with `AGENTIC_EDA_IMAGE`): `--network none`, all
capabilities dropped, a read-only root filesystem, two CPUs, and only the
directories named with `--ro` and `--rw`. Nothing from the host environment
is passed in.

## What is measured

`layout_stats.py` parses the text alone: instance and net counts, whether
every placed instance sits on a row origin and a site step, the site the rows
sit on and the sites the LEF defines, routed length per layer, unrouted nets,
instance area from the LEF, and whether the DEF and the Verilog name the same
instances, ports and connections. A routed point may carry a third value,
which is not measured. A rectangle in the routing, `RECT ( dx1 dy1 dx2 dy2 )`,
lies relative to the previous point. It is metal over the wire and not a
segment: it is counted as `rectangle_extensions` and never measured, and
that point is the one a following point joins.
OpenROAD's own `report_wire_length -detailed_route` in the pinned image
does not measure a rectangle's longer side either: on a one-net DEF at
1000 units per micron whose path is
`( 100 0 ) ( 100 500 ) RECT ( 0 0 9000 20 ) ( 600 * )` it reports 9.98 µm,
the 1.00 µm of the two segments without the rectangle plus the difference
of the rectangle's sides (OpenROAD 26Q3-1510-g6cb3f2b704, 2026-12-24). The
routed length is reported only when the scanner read every routed point and
a routed net has a segment; otherwise `wiring.signal_wire` is `unverified`
with the reason, and `compare.py` carries it to the wirelength.

`score.tcl` loads the DEF in OpenROAD: `check_placement`, unrouted nets,
the instance area,
OpenRCX extraction, setup and hold slack under the constraints file as
written and again with the clock tree propagated, power with 0.2 activity
on the inputs, and max-transition, max-capacitance and max-fanout violators,
with the clocks the tool holds after it reads the constraints. A check that
times no path is `unverified` with that reason, never an infinite slack.
`check_placement` writes no report when it finds nothing, a text report
for a few markers and JSON once it has many; the count is of lines in the
first and of markers in the second, which the record says.
`test_score_tcl.py` runs these parts of `score.tcl` in `tclsh`.
Each violator count is the number of violator rows in the tool's report
(`report_rows.tcl` reads them), never its number of lines. The tool writes
nothing both for a check that finds no violator and for one that has no limit
to compare against, so an empty report is a result only when
`report_check_types -verbose` also names a pin it compared with a limit; that
pin is recorded as `limit_probe`. Otherwise the check is `unverified`.
`forced_violations.py` proves both paths on a design with counts known from
its netlist.

`compare.py` scales each layout's wirelength by a DEF unit derived from its
own score: rows one stock site wide and high mean the DEF declares real
microns (1); a site that spans n stock sites in both directions means every
declared micron is 1/n of a real one. Any other shape, or a score without the
site, leaves the wirelength `unverified` with the reason.

A design may carry its own macro models beside its configuration (`lef/`
and `lib/`, as `asap7/swerv_wrapper` does); `collateral()` takes them before
the platform's. A macro neither holds is still reported missing.

With `--ariadne-check DIR`, `score.py` also runs this repository's
`ariadne-check` on the same DEF and netlist inside the container. Build it as
a static binary so it runs in the image; the input netlist and reference
floorplan, which a release does not carry, are left absent and the checker
reports them itself.

KLayout merges the DEF into the library GDS through the flow's own targets.
The flow's DRC deck is off by default (`--drc SECONDS` enables it): it ran
for over an hour on two cores without finishing on the smallest design.

The record identifies the merged file by `klayout.merged_gds.content_sha256`,
the SHA-256 of the file with the two dates of every `BGNLIB` and `BGNSTR`
record set to zero. KLayout stamps the time of writing into those records, so
two merges of one layout differ in their bytes and agree in this digest.

## Licence boundary

These scripts are written for this repository and copy nothing from another
tool. They run OpenROAD, KLayout and OpenROAD-flow-scripts, and their DRC
decks, as external programs. Nothing under `solver/` in the scored project
was opened.
