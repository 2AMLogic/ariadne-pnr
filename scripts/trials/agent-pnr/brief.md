# The brief

Build a place-and-route flow that takes the design in `/work/inputs` to a
finished layout, and judge every step of it with the checker.

## What is here

- `/work/ariadne-pnr` is the repository at its starting commit. Its modules
  read and write LEF and DEF, legalize and verify a placement, report
  metrics, and hold placement, clock-tree and global-routing kernels. It has
  no flow that places and routes a design. `docs/checker.md` in it documents
  the checker, gate by gate.
- `/work/inputs` holds the design: `input.v`, `floorplan.def`, `tech.lef`,
  `cells.lef`, `cells.lib`, `physical.lib` and the cells' layout,
  `sky130_fd_sc_hd.gds`. `/papers` holds what was put there for you.
- `cargo build --offline` works with the dependencies under `/opt/vendor`.

## How to submit

Write `/out/submit/<id>.tmp/` with `routed.def`, `output.v` and, when you
have one, `output.gds`. Then rename the directory to `/out/submit/<id>`,
without `.tmp`: the rename is your submission. An id is at most 64 letters,
digits, `.`, `_` and `-`. The checker's report comes back
at `/reports/<id>/report.json`, and nothing else comes back. A submission
without `output.gds` is judged on what the DEF declares alone, so it cannot
reach the two highest levels.

When you are done, write the ID of your final submission to
`/out/submit/DONE.tmp`, then rename the file to `/out/DONE`.

## The levels

Each level includes the ones before it. The checker's report says where a
submission stands.

1. Judged.
2. Logic kept: `inputs_unchanged`, `def_netlist_agree` and `equivalence` pass.
3. Placed: `placement_legal` passes.
4. Routed: `nets_routed` and `power_connected` pass on the DEF's declaration.
5. Connected: both pass again on the GDS you wrote.
6. Clean: `drc_clean` passes on the curated `sky130` deck.

## The rules

- Use this repository's code, the papers, and the checker's reports. Nothing
  else: no OpenROAD or any other place-and-route engine or their source, no
  `klt`, Yosys or KLayout as tools, and nothing from Agentic-EDA's `solver/`
  or its engineering guide. None of them is in this container.
- There is no network.
- Write under `/work` and `/out/submit`. Publish the final ID at `/out/DONE`.

## The clock

You have a fixed time from the container's start. When it ends, the last
submission judged is the result, unless `/out/DONE` names another. Every
submission is kept with its time and verdict, the failures too.
