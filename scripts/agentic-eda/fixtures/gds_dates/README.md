GDS files that KLayout 0.30.7 wrote in the image pinned in `container.sh`
on 2026-12-24, each with `Layout.write` and no save options, which is how the
flow's `do-gds-merged` ends. `make.py` is the script that wrote them.

| File | Layout | Written |
|---|---|---|
| `dated_first.gds` | `TOP` holds a box and a reference to `CHILD` at (2000, 0); `CHILD` holds a box | first |
| `dated_second.gds` | the same | 3 s later |
| `moved.gds` | the same, with the reference at (2001, 0) | with the second |

KLayout puts the time of writing into `BGNLIB` and into every `BGNSTR`, so the
first two differ in bytes and agree in every other record; `moved.gds` also
differs in the `XY` of the reference. `test_score.py` asserts both before it
compares their digests.

To write them again, from the root of the repository:

```sh
OUT=$(mktemp -d)
scripts/agentic-eda/container.sh --ro "$PWD/scripts/agentic-eda:/data/scripts" --rw "$OUT:/out" \
    -- bash -c 'source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && klayout -zz -b -r /data/scripts/fixtures/gds_dates/make.py'
```
