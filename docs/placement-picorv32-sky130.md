# PicoRV32 on SKY130: the engine compared with OpenROAD

On 2026-12-29, `ariadne-place` and OpenROAD each placed all 7,300 components
of the PicoRV32 checker floorplan, at their defaults and once more at each
other's density target. All four runs completed and are legal. This is the
larger companion of the [SERV comparison](placement-serv-sky130.md), which
defines the metrics and the timers. Routing is outside its scope.

## Result

**The engine has the lower HPWL, and takes longer.** At defaults its HPWL is
16.3% below OpenROAD's, its L1 legalization displacement 8.4% larger and its
whole command 6.5 to 8.8 s, against 2.5 to 2.7 s for OpenROAD's two placement
commands (4.8 to 8.0 s for the whole OpenROAD process). At a shared target the
HPWL lead is 9.3% (both 1.0) and 7.6% (both 0.7).

| `ariadne-metrics`, DBU of 1000 per um | Engine, default | OpenROAD, default | Engine, 0.7 | OpenROAD, 1.0 |
|---|---|---|---|---|
| Density target | 1.0 | 0.70 | 0.7 | 1.0 |
| HPWL | 261,383,487.5 | 312,429,165 | 288,690,292.5 | 288,234,012.5 |
| Rectilinear Steiner estimate | 334,718,177.5 | 400,274,555 | 371,996,475 | 364,195,385 |
| Displacement, L1 sum over 7,300 cells | 21,099,034 | 19,458,194 | 10,716,800 | 28,968,898 |
| mean | 2,890.3 | 2,665.5 | 1,468.1 | 3,968.3 |
| p95 (nearest rank) | 5,910 | 8,429 | 2,932 | 13,662 |
| max | 12,149 | 17,041 | 5,424 | 50,353 |
| Bins of the 16 by 16 grid at utilization 1 or above | 10 | 0 | 0 | 0 |
| Bins under 0.1 | 141 | 88 | 100 | 130 |

Displacement is measured from each placer's own global DEF to its legal DEF.
The bin counts are the last and first buckets of `density.histogram` in the
full `metrics.json`, of 256 bins.

## Runs

| | Engine, default | OpenROAD, default | Engine, 0.7 | OpenROAD, 1.0 |
|---|---|---|---|---|
| Stop | `overflow_reached` | finished; not named in the log | `overflow_reached` | finished; not named in the log |
| Global iterations | 364 | 446 | 400 | 462 |
| Final overflow (threshold 0.10 for the engine) | 0.09712 | 0.0981 | 0.09941 | 0.0990 |
| Components in `placed.def` | 7,300 | 7,300 | 7,300 | 7,300 |
| `check_placement -verbose` | passed | passed | passed | passed |
| `legalize::verify` | legal, 0 violations | n/a | legal, 0 violations | n/a |
| Whole process, s | 6.52, 6.56; 7.91, 8.81 | 4.77; 7.96 | 7.03; 6.50 | 16.12; 7.51 |
| Placement commands alone, global + detailed, s | unavailable | 2.354 + 0.150; 2.554 + 0.162 | unavailable | 4.301 + 1.014; 3.721 + 0.961 |
| Peak memory, MiB | 34, 34; 34, 33 | 103; 75 | 34; 34 | 127; 74 |

Values separated by `;` come from the first and second execution of the
commands under [Reproducing](#reproducing), and by `,` from the two engine
processes of one default run.

**Timing boundaries.** "Whole process" is GNU time around the command:
startup, loading, placement, legalization and both DEF writes, plus for the
engine verification and its report, and for OpenROAD the start of its Docker
container. The placement commands alone are the Tcl timers around
`global_placement` and `detailed_placement`; `ariadne-place` reports no time
per stage. The legality check of OpenROAD and `ariadne-metrics` are outside
every timer. The host was shared, with a one-minute load average of about 18
to 19 around the first swapped runs, so these times describe these runs and are no
general speed claim.

**Memory scopes differ and are not compared.** The engine figure is the peak
resident set of the `ariadne-place` process. The OpenROAD figure is the
`memory.peak` of its container's cgroup, whole process and page cache
included. Memory of its placement commands alone is unavailable.

## Reading the result

- At OpenROAD's target of 0.7 the engine's HPWL rises 10.4% and its
  displacement halves. At the engine's target of 1.0 OpenROAD's HPWL falls
  7.7%, while its displacement grows 48.9% and its maximum reaches 50.4 um.
- At different targets but similar HPWL (engine 0.7, OpenROAD 1.0), the
  engine's is 0.16% higher.
- The engine's default placement has 10 full bins and 141 nearly empty ones;
  OpenROAD's default has no full bin. Lower HPWL here says nothing about
  routability or timing, which were not measured.

No stage stopped and no check failed, so no measurement was lost to a defect.

## Input and versions

The floorplan DEF is `floorplan()` of
[`run.py`](../scripts/checker/run.py) on the sources pinned in
[`manifest.json`](../scripts/checker/manifest.json): `YosysHQ/picorv32`
`ef203c2`, 40% utilization, 5 um core margin, ports placed by `place_pins`.

| | |
|---|---|
| Components | 7,300, all unplaced, 1,565 flip-flops, no fixed cell |
| Pins / nets | 409 / 7,402 |
| Die; core | 451.845 um square; (5.06, 5.44) to (446.66, 446.08) um |
| Rows | 162 |
| Cell area | 78,091.146 um2 |
| Revision of the engine | `c53248f9f8e4132f538697bb2a0918b45b914b2f` |
| Host | Intel Xeon Platinum 8488C, 16 logical CPUs, 30 GiB, Linux 7.0.0-1021-aws, shared |
| `klt` | `0.10.14` (manifest pin, run through `uvx`) |
| Yosys | `0.67+post` (`b8e7da6f`) |
| OpenROAD | `26Q3-1510-g6cb3f2b704`, image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b` |
| `rustc` | 1.101.0 (`4fe83d837`) |
| PDK | `sky130A`, `open_pdks` `f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`, pinned digests |

| File | SHA-256 |
|---|---|
| Floorplan DEF (2 builds) | `672511c4b9013320c1add377d9ce5abb57da1f5dcc86c282d166edeb766da0b5` |
| Engine `placed.def`, default (4 processes, byte-identical within and across runs) | `46582ee01dd2acf3787b0597a23c44bb45ee0383170266b73b6fd157d67a020c` |
| OpenROAD `placed.def`, default (2 runs) | `efc0557f7bc47f4b04677c232216772e83449422b855a7695b9665a6e374b6e3` |
| Engine `placed.def`, 0.7 (2 runs) | `d48a38902649d2443a102540924459aa8d513f6b52da09fe5db74e81a69419c4` |
| OpenROAD `placed.def`, 1.0 (2 runs) | `4a94360ff8f1d793bd31ab84e6155b88d8150dbd40fac422938ea6a192b206db` |

## Reproducing

Needs `yosys`, `docker` with the pinned image, `/usr/bin/time`, `uv` and an
installed sky130A ([details](checker-baselines.md#reproducing)). From the
repository root, the default runs (the `klt` wrapper supplies the pinned
version; run the last command twice to repeat them):

```sh
cargo build --release -p ariadne-pnr --bin ariadne-metrics --bin ariadne-place
W=/tmp/pico326
mkdir -p $W/bin
printf '#!/bin/sh\nexec uvx --from klayout-tools==0.10.14 klt "$@"\n' > $W/bin/klt
chmod +x $W/bin/klt
python3 scripts/checker/run.py place picorv32 --work $W \
  --placer target/release/ariadne-place --metrics target/release/ariadne-metrics
```

`run.py` puts `$W/bin` first on `PATH` and writes the `openroad` wrapper there.
The defaults and results are in `$W/picorv32/placement.json` and, under its
`run_directory`, in `placement/`. The swapped runs reuse that floorplan and
those LEFs:

```sh
A=$W/picorv32/$(jq -r .run_directory $W/picorv32/placement.json)
S=$A/swapped F=$A/build/floorplan.def
L="--lef $A/submission/tech.lef --lef $A/submission/cells.lef"
export PATH=$W/bin:$PATH PDK_ROOT=${PDK_ROOT:-$HOME/.ciel}
export OPENROAD_CHECKER_LEF="$A/submission/tech.lef $A/submission/cells.lef"
mkdir -p $S/engine $S/openroad
cp scripts/checker/check-placement.tcl $S/
sed 's/^global_placement$/global_placement -density 1.0/' \
  scripts/checker/place.tcl > $S/place.tcl

/usr/bin/time -f '%e s %M KiB' -o $S/engine/time target/release/ariadne-place $L \
  --def $F --target-density 0.7 --def-out $S/engine/placed.def \
  --global-def-out $S/engine/global.def --output $S/engine/telemetry.json
(cd $S && OPENROAD_CHECKER_DEF=$F OPENROAD_CHECKER_GLOBAL=$S/openroad/global.def \
  OPENROAD_CHECKER_OUT=$S/openroad/placed.def OPENROAD_CHECKER_PEAK=$S/openroad/peak \
  /usr/bin/time -f '%e s %M KiB' -o openroad/time \
  openroad -no_init -exit place.tcl > openroad/log)

for t in engine openroad; do
  (cd $S && OPENROAD_CHECKER_DEF=$S/$t/placed.def \
    openroad -no_init -exit check-placement.tcl > $t/check.log)
  target/release/ariadne-metrics $L --def $S/$t/placed.def \
    --reference $S/$t/global.def --output $S/$t/metrics.json
done
```

`openroad/peak` is in bytes. A passing check log holds
`ARIADNE CHECK_PLACEMENT passed`.
