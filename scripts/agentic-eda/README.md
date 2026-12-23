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
| Record the flow's inputs | `orfs_inputs.py` | container | no |
| Compare with Table 3 | `compare.py` | host | no (JSON only) |
| Identify the flow commit | `orfs_tree_commit.py` | host, git | no |

```sh
WORK=/tmp/agentic-eda
scripts/agentic-eda/download.sh "$WORK/downloads"
scripts/agentic-eda/container.sh --ro "$WORK/downloads:/downloads" --ro "$PWD/scripts/agentic-eda:/scripts" \
    --rw "$WORK:/out" -- python3 /scripts/verify_digests.py --downloads /downloads --out /out \
    --pinned /scripts/release-v1.0.0.assets.json
RUSTFLAGS='-C target-feature=+crt-static' cargo build --release \
    --target x86_64-unknown-linux-gnu -p ariadne-pnr --bin ariadne-check
scripts/agentic-eda/score.py --work "$WORK" --results docs/evaluations/agentic-eda/scores \
    --ariadne-check "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release" ng45-bp_fe asap7-bp_fe
scripts/agentic-eda/compare.py --table3 docs/evaluations/agentic-eda/table3.json \
    --scores docs/evaluations/agentic-eda/scores --out docs/evaluations/agentic-eda/comparison.json \
    ng45-bp_fe asap7-bp_fe
```

A layout id is `<node>-<design>`: `ng45-` or `asap7-` followed by `bp_fe`,
`bp_be`, `swerv_wrapper`, `black_parrot`, `bp_multi`, `ariane133`, `ariane136`.

To calibrate the scorer against the flow itself, run the flow in the same
image on a writable copy of `flow/`, then score its result with
`score.py --source baseline`:

```sh
scripts/agentic-eda/container.sh --rw "$WORK/flow:/OpenROAD-flow-scripts/flow" -- bash -c \
    'source /OpenROAD-flow-scripts/env.sh && cd flow && NUM_CORES=2 \
     make DESIGN_CONFIG=designs/nangate45/bp_fe_top/config.mk'
# link results/<platform>/<design>/base/6_final.def and 6_final.v to
# $WORK/baseline/ng45-bp_fe/, then:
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
every placed instance sits on a row origin and a site step, routed length
per layer, unrouted nets, instance area from the LEF, and whether the DEF
and the Verilog name the same instances, ports and connections.

`score.tcl` loads the DEF in OpenROAD: `check_placement`, unrouted nets,
OpenRCX extraction, setup and hold slack under the constraints file as
written and again with the clock tree propagated, power with 0.2 activity
on the inputs, and max-transition, max-capacitance and max-fanout violators.

With `--ariadne-check DIR`, `score.py` also runs this repository's
`ariadne-check` on the same DEF and netlist inside the container. Build it as
a static binary so it runs in the image; the input netlist and reference
floorplan, which a release does not carry, are left absent and the checker
reports them itself.

KLayout merges the DEF into the library GDS through the flow's own targets.
The flow's DRC deck is off by default (`--drc SECONDS` enables it): it ran
for over an hour on two cores without finishing on the smallest design.

## Licence boundary

These scripts are written for this repository and copy nothing from another
tool. They run OpenROAD, KLayout and OpenROAD-flow-scripts, and their DRC
decks, as external programs. Nothing under `solver/` in the scored project
was opened.
