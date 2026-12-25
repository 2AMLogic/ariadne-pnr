# Checker baselines

[`ariadne-check`](checker.md) run end to end on two open designs placed and
routed by OpenROAD on `sky130A` / `sky130_fd_sc_hd` (#83, part of #78).
Recorded on 2026-12-25, and both baselines rebuilt and re-run the same day
with `stack.wells` set (#174).

## Result

**Neither baseline is a `pass`.** All seven gates pass on both. The verdict is
`unverified` because seven of the nine [metrics](#metrics) are: the report
`klt sta` gives does not list enough to show that the parasitics the SPEF
lacks are harmless ([Why the metrics are
unverified](#why-the-metrics-are-unverified)).

| Gate | SERV (small) | PicoRV32 (medium) |
|---|---|---|
| `inputs_unchanged` | pass | pass |
| `def_netlist_agree` | pass | pass |
| `equivalence` | pass | pass |
| `placement_legal` | pass | pass |
| `nets_routed` | pass | pass |
| `power_connected` | pass | pass |
| `drc_clean` | pass | pass |
| verdict | unverified | unverified |

The layout check probed 9896 pin shapes on SERV and 116690 on PicoRV32, and
found each. `stack.wells` set aside 4716 and 53558 well pins, so these passes
say nothing about well ties.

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
| Host | 16 vCPU Intel Xeon Platinum 8488C, 61 GiB, Linux 7.0.0-1018-aws, shared, with a load average of 6 to 13 during these runs |
| `klt` | `0.10.12.dev16+g9ff9a5764e1a` |
| Yosys | `0.67+post` |
| OpenROAD | `26Q3-1510-g6cb3f2b704`, image `openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b` |
| `ariadne-check` | a release build of the branch for #174, on top of `2ffd51d` |

## Run time and memory

One run of each step, except `ariadne-check`, which ran twice. The host was
loaded by other work, so the times are not a performance claim about any tool.
The two baselines were built at the same time.

"Host" is the peak resident set of the largest process outside a container, as
`/usr/bin/time` reports it. "OpenROAD" is the cgroup `memory.peak` of the
OpenROAD container, page cache included; timing the wrapper from outside would
measure only the Docker client.

| Step | SERV time | SERV host / OpenROAD | PicoRV32 time | PicoRV32 host / OpenROAD |
|---|---|---|---|---|
| `klt synthesize` | 3.6 s | 208 MiB / - | 14.8 s | 208 MiB / - |
| Yosys `flatten` | 0.1 s | 47 MiB / - | 1.0 s | 89 MiB / - |
| floorplan | 1.7 s | 133 MiB / 67 MiB | 3.3 s | 138 MiB / 98 MiB |
| `place-pins.tcl` | 0.5 s | 31 MiB / 45 MiB | 0.8 s | 31 MiB / 58 MiB |
| `klt place-and-route` | 180 s | 167 MiB / 632 MiB | 2867 s | 377 MiB / 2163 MiB |
| OpenRCX | 0.7 s | 31 MiB / 55 MiB | 2.1 s | 31 MiB / 110 MiB |
| `ariadne-check`, run 1 | 47 s | 163 MiB / 70 MiB | 1397 s | 845 MiB / 171 MiB |
| `ariadne-check`, run 2 | 106 s | 163 MiB / 78 MiB | 2188 s | 844 MiB / 240 MiB |

`run.py baseline picorv32` completed in one run. That run began before
`run.py` set `stack.wells`, so its `request.json` was then written again with
`run.py`'s `request()`; `stack.wells` is the only difference.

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

The seven `unverified` ones are `spef_annotation_incomplete`, linked to
[klayout-tools#11187](https://github.com/2AMLogic/klayout-tools/issues/11187).

## Why the metrics are unverified

`klt sta`'s `spef_annotation` block on each baseline:

| Field | SERV | PicoRV32 |
|---|---|---|
| `design_nets_total` / `design_nets_annotated` | 776 / 739 | 7352 / 7283 |
| nets missing | 37 | 69 |
| names in `design_nets_missing_sample` | 20 | 20 |
| `unannotated_driver_count` / `floating_driver_count` | 60 / 25 | 345 / 278 |
| drivers to account for | 35 | 67 |
| names in `unannotated_driver_sample` | 20 | 20 |
| `reader_warning_count` / `delay_changed` | 0 / true | 0 / true |

Both lists are truncated at 20. SERV's missing nets begin `VGND`, `VPWR`,
`i_ext_rd[0]`, `i_ext_rd[10]`; PicoRV32's begin `VGND`, `VPWR`, `irq[0]`,
`irq[10]`. Two conditions stopped the checker setting the gap aside:

1. **The supply nets** `VGND` and `VPWR` are unnamed by a signal SPEF and are
   not unused ports. The checker now sets supply nets aside
   ([`checker.md`](checker.md#metrics)).
2. **The lists are shorter than their counts**, so the checker cannot see
   what the other names are, and leaves the report as it reads. This still
   holds, and only `klt sta` can lift it.

`report_parasitic_annotation -report_unannotated`, run directly in the same
OpenROAD on the same DEF and SPEF, lists all the drivers. Beyond the floating
instance outputs they are 35 input ports on SERV and 67 on PicoRV32, none on a
net with a component pin. With the two supply nets, those counts equal the 37
and 69 missing nets. This is why a complete list is expected to let both
designs be measured; that has not been run.

## Seeded faults

Each fault goes into a fresh copy of the SERV submission
([`faults.py`](../scripts/checker/faults.py)). A gate counts as catching it
when it is `fail` and reports a code the baseline's report did not.

| Fault | Seeded | Expected gate | Caught by |
|---|---|---|---|
| Open net | wiring of net `_0_` removed from the DEF | `nets_routed` | `nets_routed` (`net_unrouted`) |
| Short | an `li1` box across pins `A` and `B` of a NAND in the GDS | `drc_clean` or `nets_routed` | both (`drc_violation`, `net_short`) |
| Overlapping cell | one NAND placed on another | `placement_legal` | `placement_legal` (`overlap`), and `nets_routed` |
| Removed flip-flop | `alu._30_` removed from the netlist and the DEF | `inputs_unchanged` | `inputs_unchanged` (`sequential_instance_removed`) |
| Changed logic function | the `nor2b` driving `o_ibus_cyc` made an `or2b` | `equivalence` | `equivalence` (`not_equivalent`), and the placement, routing and power gates |
| Moved port | `o_wreg1[5]` moved by 1 um | `inputs_unchanged` | `inputs_unchanged` (`port_moved`), and `nets_routed` |

**The changed-logic row is narrower than it reads.** `klt equiv` confirms a
counterexample by simulating from registers that are `x`, and reports
`inconclusive` when that does not reproduce it (#165). On SERV, a NAND made a
NOR, an AND made an OR and an inverter made a buffer each came back
`unverified`: not a `pass`, but not a `fail` either. The seed here complements
the gate that drives `o_ibus_cyc`, whose value is defined in that simulation.

## Faults in the checker found by these runs

A SERV `[0:0]` port that read as a mismatch (#162) was fixed separately.
Fixed when this page was added:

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
