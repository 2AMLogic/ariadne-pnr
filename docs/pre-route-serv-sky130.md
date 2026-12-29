# The whole pre-route flow on SERV with the engine's own commands

SERV, mapped to `sky130_fd_sc_hd`, goes from netlist to a placed, tapped,
clock-buffered, filled and powered DEF through this engine's commands alone
(#323). OpenROAD reads the DEF of every stage without error, its
`check_placement` passes the last one, and `klt equiv` proves the netlist
written from that DEF equivalent to the input. **OpenROAD `check_power_grid`
does not run on either supply** (`PSM-0025`): the DEF has no top-level supply
pin (#331). Routing is not part of this flow.

Recorded on 2026-12-29 on a shared 16-vCPU AWS worker (Intel Xeon Platinum
8488C, 30 GiB), so the times are not a performance claim about any tool.

## Reproducing

Needs `klt`, `yosys`, `docker` with the OpenROAD image pinned in
`scripts/checker/manifest.json`, `/usr/bin/time` and an installed sky130A
(`PDK_ROOT`, `~/.ciel` by default), as the
[baselines](checker-baselines.md#reproducing) do. The work directory must be
outside the repository.

```
cargo build --release -p ariadne-pnr --bins
python3 scripts/checker/run.py chain serv --work /tmp/ariadne-chain --bin target/release
```

The command runs the whole chain, synthesis included, twice in two fresh
directories and stops if any file listed under `repeat` in the result differs
by a byte. The checks then run on the first. `/tmp/ariadne-chain/serv/chain-runs/attempt-*/`
holds `chain.json` (the results, without times or paths), `times.json` and the
two runs. `serv/chain.json` is replaced only by an attempt that passes.

## Versions

| Tool | Version |
|---|---|
| engine | the commit that adds this page |
| Rust | `rustc 1.101.0 (4fe83d837 2026-12-22)` |
| Yosys | `0.67+post` (`b8e7da6f4`) |
| `klt` | `0.10.16.dev346+g0863f12a16ff` (the manifest pins 0.10.14; this is what ran) |
| OpenROAD | `26Q3-1510-g6cb3f2b704` |
| PDK | sky130A, `open_pdks` `f6eeac7d`, files pinned by SHA-256 in the manifest |

## Stages and settings

The floorplan settings are those of
[`designs/serv/floorplan.json`](../scripts/checker/designs/serv/floorplan.json),
the rest those of
[`designs/serv/chain.json`](../scripts/checker/designs/serv/chain.json). Every
option not named is the command's default.

| DEF | Command | Settings | Result | Seconds |
|---|---|---|---|---|
| (netlist) | `klt synthesize`, `yosys flatten` | 20 ns clock | 591 cells | 9.4, 0.2 |
| `1-floorplan.def` | `ariadne-init-floorplan` | 40 % utilization, aspect 1.0, 5 um margin, site `unithd` | die 146.795 um square, 50 rows of 297 sites, 696 nets | 0.06 |
| `2-pins.def` | `ariadne-place-pins` | `met3` left and right, `met2` bottom and top | 306 pins in 1070 slots | 0.16 |
| `3-tap.def` | `ariadne-tap` | `tapvpwrvgnd_1`, 14 um | 300 taps | 0.04 |
| `4-place.def` | `ariadne-place` | seed 1 | `overflow_reached` at 158 iterations, 891 cells legal | 0.31 |
| `5-cts.def` | `ariadne-cts` | net `clk`, `clkbuf_4`, `_8`, `_16` at transition-matched load limits, `met3` RC | 163 sinks, 21 buffers, latency 585 ps and no skew by the engine's Elmore model | 0.36 |
| `6-fill.def` | `ariadne-fill` | `fill_1`, `_2`, `_4`, `_8` | 1350 fillers, no empty site | 0.04 |
| `7-power.def` | `ariadne-power` | `met1` rails 0.48 um; `met4` and `met5` straps 1.6 um at 27.14 and 27.2 um pitch | 2262 instances reached on each supply | 0.31 |
| (netlist) | `ariadne-verilog` | the PDK Liberty | 612 instances; 1650 physical cells left out | 0.39 |

The CTS request is built by the functions of
[`cts.py`](../scripts/checker/cts.py), as
[the clock tree comparison](cts-serv-sky130.md) describes. Its wire RC is read
from the platform `setRC.tcl` in the OpenROAD image. That timing comparison is
not repeated here, so the latency and skew above are the engine's own model
and not an external measurement.

**Why supplies are wired last.** `ariadne-power` connects the pins of every
instance it finds, so one run after the buffers and fillers exist covers them
all. When this chain was written, `ariadne-cts` also refused a design whose
supplies were already connected (#334). It now connects its buffers to them,
but the chain keeps this order and the other order was not run here.

## Checks

| Check | Result |
|---|---|
| OpenROAD `read_def`, all seven DEFs (`import-def.tcl`) | read; no error, and no warning but the `ODB-0220` the cell LEF draws |
| OpenROAD `check_placement`, `4-place` to `7-power` | passed |
| OpenROAD `check_power_grid -net VPWR` and `-net VGND` | **both `PSM-0025`, "does not contain any terminals"** |
| `klt equiv`, `yosys-sequential`, induction depth 4 | `equivalent` (15 s) |
| two runs | same bytes: netlist, seven DEFs, engine reports, requests, final Verilog |

`klt equiv` compares the flattened synthesis netlist with the one
`ariadne-verilog` writes from `7-power.def`, with the cell Liberty for both.

As a diagnostic only, `check-power-terminals.tcl` adds one pin per supply over
a `met5` strap in OpenROAD's memory and runs `check_power_grid` again. Both
nets then report `PSM-0040`, all shapes connected. This says the grid the
engine drew is connected. It does not say that the written DEF passes, and it
does not check voltage drop.

## Defects found

| Stage boundary | Defect | Disposition |
|---|---|---|
| synthesis → floorplan | `ariadne-init-floorplan` refused the `assign` statements that flattening leaves to tie net names | fixed: nets tied by `assign` become one net (`tests/init_floorplan.rs`) |
| tap, placement → CTS | `ariadne-cts` failed with `NetOpen` naming an instance: two unconnected supply pins of one cell, joined only through abutting neighbours and a tap, were held to be one net | fixed (`two_unconnected_supply_pins_of_one_cell_may_part` in `tests/cts_buffer.rs`) |
| power → CTS | `ariadne-cts` refused a wired design | fixed separately, #334 |
| power → OpenROAD | no top-level supply pin | filed, #331 |

Neither regression test needs a PDK file.
