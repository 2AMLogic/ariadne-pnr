# Checker baselines

[`ariadne-check`](checker.md) run end to end on two open designs placed and
routed by OpenROAD on `sky130A` / `sky130_fd_sc_hd` (#83, part of #78).
Recorded on 2026-12-25.

## Result

**Neither baseline is a `pass`.** The gates that are not `pass` are explained
under [What does not pass](#what-does-not-pass); they are limits of the
checker and of the programs it runs, found by these runs.

| Gate | SERV (small) | PicoRV32 (medium) |
|---|---|---|
| `inputs_unchanged` | pass | pass |
| `def_netlist_agree` | pass | pass |
| `equivalence` | pass | pass |
| `placement_legal` | pass | pass |
| `nets_routed` | **unverified** | **unverified** |
| `power_connected` | **unverified** | **unverified** |
| `drc_clean` | pass | pass |
| verdict | unverified | unverified |

Seeded into the SERV baseline, each of the six faults of #83 is caught by the
expected gate ([Seeded faults](#seeded-faults)).

## Designs

| | SERV | PicoRV32 |
|---|---|---|
| Upstream | [`olofk/serv`](https://github.com/olofk/serv) | [`YosysHQ/picorv32`](https://github.com/YosysHQ/picorv32) |
| Commit | `f200eb2ed7b69ac1c6b8eddd47654522aeee5ce8` | `ef203c2b0a3fb793280f5114941416c425c5b461` |
| Licence | ISC | ISC |
| Top module, default parameters | `serv_top` (the register file RAM is outside it) | `picorv32` (register file in flip-flops) |
| Synthesized cells / flip-flops | 591 / 163 | 7300 / 1565 |

[`scripts/checker/manifest.json`](../scripts/checker/manifest.json) pins every
input by SHA-256: each RTL and licence file, the technology LEF, the cell LEF
and the Liberty of `open_pdks f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`. No
file comes from an EDA tool's repository. The requests are committed under
[`scripts/checker/designs/`](../scripts/checker/designs/); place-and-route runs
with `seed: 1`, a 20 ns clock and 2 threads.

## Reproducing

Needs `klt`, `yosys`, `docker` with the pinned OpenROAD image, `/usr/bin/time`
and an installed sky130A (`PDK_ROOT`, `~/.ciel` by default).

```
cargo build --release -p ariadne-pnr --bin ariadne-check
for design in serv picorv32; do
  python3 scripts/checker/run.py baseline $design --work /tmp/checker
  python3 scripts/checker/run.py check $design --work /tmp/checker \
    --checker target/release/ariadne-check
done
python3 scripts/checker/run.py faults serv --work /tmp/checker \
  --checker target/release/ariadne-check
```

`run.py baseline` does these steps, then writes the check request beside its
files in `<work>/<design>/submission/`.

1. Fetches the RTL and checks every pin.
2. `klt synthesize`, then a Yosys `flatten`: the checker reads one module.
3. `klt place-and-route` to the floorplan, then
   [`place-pins.tcl`](../scripts/checker/place-pins.tcl). The result is the
   reference floorplan DEF: die, rows, tracks and placed ports.
4. `klt place-and-route` from that DEF to a routed design.
5. [`extract-spef.tcl`](../scripts/checker/extract-spef.tcl): OpenRCX with the
   `sky130hd` rules of the OpenROAD image.
6. Writes `physical.lib`, an empty Liberty cell for each LEF macro that has
   supply pins alone and that the PDK's Liberty leaves out (fillers and well
   taps). Without it every such component is `cell_unknown`.

The GDS and the SPEF carry the date they were written, so their digests differ
from one baseline build to the next.

## Versions and hardware

| | |
|---|---|
| Host | 16 vCPU Intel Xeon Platinum 8488C, 61 GiB, Linux 7.0.0-1018-aws, shared, with a load average of 9 to 34 during these runs |
| `klt` | `0.10.12.dev16+g9ff9a5764e1a` |
| Yosys | `0.67+post` |
| OpenROAD | `26Q3-1510-g6cb3f2b704`, image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b` |
| `ariadne-check` | release builds of the branch that adds this page: SERV checked after the fixes for #152, #162 and #164 were merged, PicoRV32 and the seeded faults before |

## Run time and memory

One run of each step, except `ariadne-check`, which ran twice. The host was
loaded by other work, so the times are not a performance claim about any tool.

"Host" is the peak resident set of the largest process outside a container, as
`/usr/bin/time` reports it. "OpenROAD" is the cgroup `memory.peak` of the
OpenROAD container, page cache included; timing the wrapper from outside would
measure only the Docker client.

| Step | SERV time | SERV host / OpenROAD | PicoRV32 time | PicoRV32 host / OpenROAD |
|---|---|---|---|---|
| `klt synthesize` | 18.7 s | 207 MiB / - | 9.2 s | 208 MiB / - |
| Yosys `flatten` | 0.4 s | 47 MiB / - | 0.8 s | 90 MiB / - |
| floorplan | 6.1 s | 133 MiB / 67 MiB | 3.0 s | 137 MiB / 98 MiB |
| `place-pins.tcl` | 0.9 s | 30 MiB / 46 MiB | 0.8 s | 31 MiB / 58 MiB |
| `klt place-and-route` | 261 s | 167 MiB / 627 MiB | 4158 s (a) | 578 MiB / 2174 MiB (a) |
| OpenRCX | 0.9 s | 31 MiB / 56 MiB | 3.5 s | 31 MiB / 138 MiB |
| `ariadne-check`, run 1 | 47 s | 163 MiB / 71 MiB | 1755 s | 845 MiB / 163 MiB |
| `ariadne-check`, run 2 | 48 s | 163 MiB / 70 MiB | 2121 s | 845 MiB / 167 MiB |

(a) Up to the last write of the routed GDS. The request then also set
`post_route_spef`, an extraction the baseline does not use; it had not
finished when the run was stopped at its two-hour limit, so the committed
requests no longer set it. The check ran on the DEF, netlist and GDS that
`klt` had written by then, with the host figure sampled from the `klt`
process (`VmHWM`). `run.py baseline picorv32` has therefore not run to
completion in one piece.

## Determinism

Two runs of one request gave byte-identical reports for both designs: the same
verdict, gates and metrics. `run.py check` fails when they differ. The reports
hold no run time or memory figure.

## Metrics

| Metric | SERV | PicoRV32 |
|---|---|---|
| `setup_wns_s` | unverified | unverified |
| `setup_tns_s` | unverified | unverified |
| `hold_wns_s` | unverified | unverified |
| `hold_tns_s` | unverified | unverified |
| `power_w` | unverified | unverified |
| `cell_area_um2` | 8524.4256 | 81002.688 |
| `routed_wirelength_um` | 26279.735 | 361962.995 |
| `max_capacitance_violations` | unverified | unverified |
| `max_transition_violations` | unverified | unverified |

## Seeded faults

Each fault goes into a fresh copy of the SERV submission
([`faults.py`](../scripts/checker/faults.py)). A gate counts as catching it
when it is `fail` and reports a code the baseline's report did not.

The six results are from a run on an earlier build of the SERV baseline, made
with `post_route_spef` still set. Its `input.v`, `floorplan.def`, `routed.def`
and `output.v` are byte-identical to those of the rebuild in the tables above.
A repeat on the rebuild was stopped by a time limit before the sixth fault.

| Fault | Seeded | Expected gate | Caught by |
|---|---|---|---|
| Open net | wiring of net `_0_` removed from the DEF | `nets_routed` | `nets_routed` (`net_unrouted`) |
| Short | an `li1` box across pins `A` and `B` of a NAND in the GDS | `drc_clean` or `nets_routed` | both (`li1.space.1`, `net_short`) |
| Overlapping cell | one NAND placed on another | `placement_legal` | `placement_legal` (`overlap`), and `nets_routed` |
| Removed flip-flop | `alu._30_` removed from the netlist and the DEF | `inputs_unchanged` | `inputs_unchanged` (`sequential_instance_removed`) |
| Changed logic function | the `nor2b` driving `o_ibus_cyc` made an `or2b` | `equivalence` | `equivalence` (`not_equivalent`), and the placement and layout gates |
| Moved port | `o_wreg1[5]` moved by 1 um | `inputs_unchanged` | `inputs_unchanged` (`port_moved`), and `nets_routed` |

**The changed-logic row is narrower than it reads.** `klt equiv` confirms a
counterexample by simulating from registers that are `x`, and reports
`inconclusive` when that does not reproduce it (#165). On SERV, a NAND made a
NOR, an AND made an OR and an inverter made a buffer each came back
`unverified`: not a `pass`, but not a `fail` either. The seed here complements
the gate that drives `o_ibus_cyc`, whose value is defined in that simulation.

## What does not pass

- **`nets_routed` and `power_connected`, `klt_components`: `unverified`,
  `layer_unmapped`.** The `sky130_fd_sc_hd` LEF draws the well pins `VPB` and
  `VNB` on `nwell` and `pwell`. A `stack` of metal and via layers cannot say
  how a well is tied, since the same contact layer also lands on transistor
  diffusion. The DEF-side checks `wired` and `pins` pass, and the faults above
  show the layout check still failing on an open or a short (#163).
- **PicoRV32 `klt_components`: nothing is probed.** The design has far more
  pin shapes than the 20 000 one run asks, so the layout check of
  `nets_routed` and `power_connected` judges no wire at all (`probe_limit`,
  #169). The report lists only `layer_unmapped` entries: the `probe_limit`
  finding is one of those omitted beyond `max_findings`.
- **Timing, power and electrical metrics: `unverified`,
  `spef_annotation_incomplete`.** The SPEF names the routed nets, but the
  timer finds drivers with no parasitics on unconnected pins and ports (35 on
  SERV). The checker sets such a gap aside only when `klt sta` lists every item
  of it and the DEF shows each to be an unused port (#164); the SERV run with
  that rule is still `unverified`. `klt place-and-route`'s own `post_route_spef`
  named 351 of 776 SERV nets, which is why the baseline extracts with OpenRCX.

The request option `stack.wells` (#163) was added to the checker after these
runs. The baselines do not set it and have not been re-run with it.

## Faults in the checker found by these runs

A SERV `[0:0]` port that read as a mismatch (#162) was fixed separately.
Fixed with this page:

- The DEF reader refused what OpenROAD writes for a routed design
  (`NONDEFAULTRULES`, `+ SHAPE`, `TAPERRULE`, patches and
  extensions), leaving every DEF gate `unverified`.
- Yosys `opt_clean` removed every cell that drives nothing, so antenna diodes
  in the DEF read as `component_not_in_netlist`, and a dangling cell missing
  from the DEF went unnoticed.
- A full diagnostic list of `unverified` findings crowded out the `fail`
  findings, so a short failed the check without naming a net.

## What the verdict does not cover

[`checker.md`](checker.md#what-the-verdict-does-not-cover) lists the limits.
For these baselines in particular:

- **One corner.** Placement, routing and the metrics' request are
  `tt_025C_1v80`. No slow or fast corner is judged.
- **Signal integrity**, crosstalk, IR drop, electromigration and antenna rules
  outside the curated DRC deck.
- **DRC is the curated `klt drc` `sky130` deck**, not the foundry's: it
  enforces a subset of the rules.
- **The DEF's routing is not compared with the GDS**, which is what the layout
  gates judge (#151).
- **Function beyond register correspondence**, and, as above, a change that
  `klt equiv` cannot reproduce is `unverified`.
