# SERV on SKY130, placed by the engine and checked by OpenROAD

On 2026-12-28, `ariadne-place` and OpenROAD each placed all 591 unplaced
components in the SERV checker floorplan. OpenROAD checked both placements
and `ariadne-metrics` measured them against their global positions. The
floorplan comes from the [checker baseline](checker-baselines.md).

## Result

**Both placements are legal, and the engine's has the lower HPWL.** The
engine's placement passes `legalize::verify` and OpenROAD
`check_placement`; its HPWL is 11.8% below OpenROAD's, for a legalization
displacement 10.2% larger. The difference is reported as found, at each
placer's default settings.

| Measured by `ariadne-metrics`, DBU of 1000 per um | Engine | OpenROAD |
|---|---|---|
| HPWL over the 696 nets | 16,950,280 | 19,223,877.5 |
| Rectilinear Steiner estimate | 19,260,007.5 | 21,876,945 |
| Legalization displacement, L1 sum over 591 cells | 1,907,698 | 1,731,418 |
| mean per cell | 3,227.9 | 2,929.6 |
| p95 (nearest rank) | 6,068 | 9,454 |
| max | 13,229 | 22,115 |
| Bins of the 16 by 16 grid at utilization 1 or above | 31 | 0 |
| Bins under 0.1 | 136 | 93 |

HPWL is `wirelength.total_hpwl`, the Steiner estimate `total_steiner`, of a
report with the default grid and envelope. Displacement is
`ariadne-metrics --reference`: for each `PLACED` component, the L1 distance
from its position in the placer's global result to its legal position, so it
is the legalization displacement. The floorplan DEF holds no placed
component and gives no floorplan reference; the global result of each placer
does.

| How each run went | Engine | OpenROAD |
|---|---|---|
| Stop | `overflow_reached` at iteration 174, overflow 0.09961 | overflow 0.0996 at iteration 331 |
| HPWL of the global result, the placer's own figure | 15,376,331 (the telemetry's `final_hpwl`) | 17,324,200 (`original HPWL` in its Placement Analysis) |
| Legalized HPWL, the tool's own figure | 16,950,280 (`ariadne-metrics` on the written DEF) | 19,231,700 (`legalized HPWL` in its Placement Analysis) |
| Displacement, the tool's own figure | L1 sum 1,907,698.09 (`Legalized::stats`, against the exact targets) | sum 2204.7 um, mean 3.7 um, max 21.2 um (its Placement Analysis) |
| Elapsed time in runs 1, 2 and 3 | Whole command 0.39, 0.27, 0.28 s | Global placement 0.242, 0.394, 0.273 s. Detailed placement 0.010, 0.028, 0.011 s |

The two HPWL figures of the global results come from each placer's own pin
model and are not compared. OpenROAD's own displacement figure is not L1
(its maximum, 21.2 um, is below the L1 maximum, 22.1 um), so it is **not
comparable** with the engine's, and the comparison above uses
`ariadne-metrics --reference` for both. OpenROAD's Placement Analysis HPWL
agrees with `ariadne-metrics` on the same DEF to within 0.05%; the two
differ in the representative point of a pin.

The two placers did not run at the same density target: the engine's default
`target_density` is 1.0 and OpenROAD's default placement target density is
0.70, as its log reports. The engine's placement fills 31 bins to a
utilization of 1 and leaves 136 nearly empty; OpenROAD's has no full bin.
Each run at the other's target, on the same host in the same session, tells
how much that setting moves the result:

| `ariadne-metrics`, DBU | Engine, `--target-density 0.7` | OpenROAD, `global_placement -density 1.0` |
|---|---|---|
| HPWL | 17,906,387.5 | 19,113,105 |
| Legalization displacement, L1 sum | 996,519 | 2,635,648 |
| max | 5,560 | 25,426 |
| Stop | `overflow_reached` at iteration 199 | iteration 340 |
| Elapsed time | Whole command 0.26 s | Global placement 0.241 s. Detailed placement 0.041 s |

Both are legal (`legalize::verify` for the engine; `check_placement` for
OpenROAD). At OpenROAD's target the engine's HPWL rises 5.6% and stays 6.9%
below OpenROAD's default run; at the engine's target OpenROAD's HPWL moves
0.6% and its displacement grows by half. The engine column is the command
shown under Settings with `--target-density 0.7` added. The OpenROAD
column uses `global_placement -density 1.0` in `place.tcl`.

### Run time

GNU time measured the entire release-build `ariadne-place` process, including
startup, LEF loading, DEF validation, placement, legalization, verification
and writing both DEFs and the JSON report. The script runs the placer a
second time in each work directory. Those repeats took 0.70, 0.27 and 0.32 s.
Wall time is recorded in the benchmark summary, outside the deterministic
placement report.

OpenROAD's Tcl timers cover the `global_placement` and `detailed_placement`
commands individually. They exclude process startup, input loading, both DEF
writes and the separate legality check. The different timing boundaries and
shared host load preclude a speed comparison.

## Detailed placement

Measured on 2026-12-29, `ariadne-place --detailed-placement`
([`place::detail`](../ariadne-pnr/src/place/detail.rs)) shortens the wires
of the engine's legal placement by 1.7%. It is off by default, and the
tables above are of runs without it.

| Measured by `ariadne-metrics`, DBU of 1000 per um | Without the pass | With the pass |
|---|---|---|
| HPWL over the 696 nets | 16,950,280 | 16,669,417.5 |
| Rectilinear Steiner estimate | 19,260,007.5 | 18,979,500 |
| Distance from the global positions, L1 sum over 591 cells | 1,907,698 | 2,244,128 |
| mean per cell | 3,227.9 | 3,797.2 |
| p95 (nearest rank) | 6,068 | 7,345 |
| max | 13,229 | 117,943 |
| OpenROAD `check_placement` | passes | passes |

The pass keeps 164 of the 21,167 moves it tries and stops after 4 passes,
the last of which keeps none (`converged`). It wins back 280,862.5 DBU, less
than a fifth of the 1.57M DBU between the global result's 15,376,331 (the
placer's own pin model, so the gap is approximate) and the legalized HPWL.
The distance from the global positions rises because a swap or a shift goes
where the nets are short, wherever the global placer had the cell.

This run reproduced the floorplan and the engine placed DEF digests of
[Determinism](#determinism), so the output without the flag is the same
byte for byte. The DEF with the pass has SHA-256
`26945610b56cf45856695da2fa6f9f5d471b75fa3e2a916b82ac157bf1b8da7a` in both
of its runs. The whole command took 0.46 s with the pass and 0.30 s without
it, one sample each on a shared host, which is no speed comparison.

The host was an Intel Xeon Platinum 8488C, 16 logical CPUs, 30 GiB, Linux
7.0.0-1021-aws; `klt` `0.10.16.dev346+g0863f12a16ff` (newer than
the manifest pin; the floorplan digest is unchanged), Yosys `0.67+post`, OpenROAD
`26Q3-1510-g6cb3f2b704` from the pinned image, `rustc` 1.101.0, the same PDK
files. The command is the one under [Reproducing](#reproducing):
`run.py place` now also places with the flag (`placement/engine-detailed/`,
`detailed` in the summary). By hand, on the same floorplan DEF:

```
ariadne-place --lef tech.lef --lef cells.lef --def floorplan.def \
  --def-out placed.def --output telemetry.json --detailed-placement
```

## OpenROAD `check_placement`

`check_placement -verbose` of OpenROAD `26Q3-1510-g6cb3f2b704` on each
placed DEF with the SKY130 LEF pair: no violation. With no violation the
command prints nothing and returns. With one it lists each violation, then
a `[WARNING DPL-0006] Site aligned check failed (591).` line per failed
check and `[ERROR DPL-0033]`, and throws. As a negative control, the
engine's global result before legalization (`global.def`, cells on arbitrary
DBU) gave exactly that: 591 cells off site.

What a pass says is that `check_placement` found nothing wrong with the 591
components on this input. The input has no fixed cell, no tap cell and no
`SPECIALNETS`, so the result says nothing about tap cells or power wiring.
The only warning in the logs is OpenROAD's on the PDK's cell LEF
(`NOWIREEXTENSIONATPIN` is obsolete), not on a DEF.

`legalize::verify` accepted the engine's DEF before it was written: 591
components placed, 0 violation.

## Determinism

| File | SHA-256 | Runs |
|---|---|---|
| Floorplan DEF | `284f830c6fada04eff81aecaf5c909978cc010e38cf9cfe4e437a0c63491ed06` | 3 benchmark floorplan builds |
| Engine placed DEF | `c75d99f7089994750573a5a759291836f062791ddb5bab35525a46056e779044` | 6 ariadne-place processes across 3 benchmark runs |
| OpenROAD placed DEF | `5914f48f753553f281cb37ca73b5fd5a4dfd1626d15637f78e46ff4c53e03c33` | 3 benchmark runs |

`run.py place` places with the engine twice, in two processes, and exits
nonzero if the two DEF differ. The three script runs, into three work
directories, gave the digests above for every file.

## Input

The reference floorplan DEF is the checker baseline's, built by
`floorplan()` in [`run.py`](../scripts/checker/run.py), the steps of
[checker-baselines.md](checker-baselines.md#reproducing) up to
`place-pins.tcl` that `baseline()` also runs: SERV at `olofk/serv` `f200eb2`,
synthesized by `klt synthesize` and flattened by Yosys, floorplanned by
`klt place-and-route` at
40% utilization with a 5 um core margin, pins placed by OpenROAD
`place_pins`. No PDK file is committed; `manifest.json` pins the three
`sky130A` / `sky130_fd_sc_hd` files by SHA-256 and `run.py` checks them.

| | |
|---|---|
| Components | 591, all unplaced in the floorplan DEF, 163 flip-flops |
| Top-level pins | 306 |
| Nets | 696 regular, no special net |
| Die | 146.79 by 146.79 um; core (5.06, 5.44) to (141.68, 141.44) um |
| Rows | 50, of site `unithd` 0.46 by 2.72 um, alternating `N` and `FS` |
| Units | 1000 DBU per um in the DEF and both LEF files |
| Cell area | 7484.6784 um2, the sum of the 591 LEF `SIZE` footprints (`density.movable_area`) |

## Settings

**Engine.** The benchmark runs the shipped placement command with its defaults.

```
ariadne-place --lef tech.lef --lef cells.lef --def floorplan.def \
  --def-out placed.def --global-def-out global.def --output telemetry.json
```

Target density is 1.0, the overflow threshold is 0.10, the iteration limit is
1000 and the seed is 1. Periphery bias and cohesion are disabled. The design
has no `GUIDE` region or timing guidance. Each net weighs one. The command
validates the DEF against the LEFs and verifies the legalized design before
publishing. Its `ariadne-pnr/global-place/3` report records the legalization
statistics and verifier counts.

**OpenROAD.** `global_placement` with no option: the log reports a placement
target density of 0.70, a 16 by 16 bin grid, 331 iterations to overflow
0.0996, timing- and routability-driven modes off. `detailed_placement` with
no option: the negotiation legalizer, a maximum displacement of 500 sites
and 100 rows as the log reports, converging in one iteration from 46
violations. The design is written before and after it.

## Versions and hardware

| | |
|---|---|
| Host | Intel Xeon Platinum 8488C, 16 logical CPUs (8 cores, 2 threads each), 61 GiB, Linux 7.0.0-1018-aws, shared |
| `klt` | `0.10.14` (manifest pin) |
| Yosys | `0.67+post` (`b8e7da6f`) |
| OpenROAD | `26Q3-1510-g6cb3f2b704`, image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b` |
| `rustc` | 1.99.0 (`b940084d7`), release build of `ariadne-place` and `ariadne-metrics` for #251 |
| PDK | `open_pdks` `f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`, `sky130A`, every file at its pinned digest |

The measurement host had no Docker installation. A local launcher ran
OpenROAD with the executable, shared libraries and Tcl runtime unpacked from
the pinned image. It also used GNU time from the image and a workspace
temporary directory. The floorplan steps, placement commands, Tcl scripts
and metric calculations came from the repository driver.

## Reproducing

Needs what the checker needs ([`klt`, `yosys`, `docker` with the pinned
image, `/usr/bin/time`, an installed
sky130A](checker-baselines.md#reproducing)), and a release build of the
crate. Run from the repository root:

```
cargo build --release -p ariadne-pnr --bin ariadne-metrics --bin ariadne-place
python3 scripts/checker/run.py place serv --work /tmp/placement \
  --placer target/release/ariadne-place \
  --metrics target/release/ariadne-metrics
```

The steps print their wall time and memory. Each run builds its floorplan and
places it in a new `<work>/serv/placement-runs/attempt-*/`, so it leaves a
checker baseline in the same work directory and earlier runs as they were.
The attempt's `placement/` holds `engine/` and `openroad/`, each with
`placed.def`, `global.def` and `metrics.json`, the engine's `telemetry.json`
and `logs/` with the output of every placement step.
`<work>/serv/placement.json` is the summary this page's figures come from. It
is replaced only when a run passes, and its `run_directory` names the attempt.
Run it twice into two work directories and compare the digests for the
determinism table. The command exits nonzero when the engine's two DEFs of either kind differ, a placed
DEF's component count differs from the floorplan's, or a legality check fails.

## Files

- `floorplan()` in [`run.py`](../scripts/checker/run.py): the baseline's
  steps up to the floorplan DEF, which `baseline()` now calls too.
- [`place.py`](../scripts/checker/place.py): the experiment, `run.py place`;
  [`test_place.py`](../scripts/checker/test_place.py) checks its log parsers
  and the Tcl timing boundaries.
- [`place.tcl`](../scripts/checker/place.tcl): OpenROAD's two placers and
  the two DEF writes.
- [`check-placement.tcl`](../scripts/checker/check-placement.tcl): OpenROAD
  `check_placement -verbose`.
- [`ariadne-place`](../ariadne-pnr/src/bin/place.rs) calls `place` and
  `legalize::verify` and publishes the legalized DEF, global DEF and report.
- `ariadne-metrics --lef` takes the technology LEF followed by the cell
  LEFs, the order of the `lef` list of a check request; before it took one
  file and could not read the SKY130 pair.
