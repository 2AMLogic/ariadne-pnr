# Routed counter on GF180MCU

Ariadne routed all 62 signal nets of the committed 8-bit counter on
`gf180mcuD`. Two runs from RTL produced byte-identical routed DEF, route-only
GDS, full-layout GDS, SPEF and reports. Both passed all eight `ariadne-check`
gates, OpenROAD placement and supply checks, and sequential equivalence. That
run failed hold by 0.229 ns. With [hold repair](#hold-repair), eight delay
cells bring the routed hold slack to 0.303 ns, all eight gates pass and setup
still holds. A separate run of the installed PDK's native DRC deck reported
nine findings on the full layout without the repair. Opt-in
[density fill](#density-fill) raises the metal densities but clears none of
them, and it adds none. Everything below describes the run without repair or
fill unless it says otherwise.

## Reproduce

Use Python 3.11 or newer, GNU time, Cargo, Yosys with its matching ABC,
`klayout-tools==0.10.14`, and the OpenROAD image pinned in the
[manifest](../scripts/checker/manifest.json). Set `PDK_ROOT` to the directory
containing the installed open_pdks `gf180mcuD` (default `~/.ciel`). Docker is
the default launcher. For a local installation of the pinned image's tools
and platform files, set `ARIADNE_ORFS_ROOT` to its `OpenROAD-flow-scripts`
directory.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p ariadne-pnr --bins
work=$(mktemp -d /tmp/ariadne-gf180.XXXXXX)
python3 scripts/checker/gf180_counter.py --work "$work" --bin "$PWD/target/release"
set -- "$work"/counter/chain-runs/attempt-*
attempt=$1
jq '{versions, routing, check, repeat}' "$work/counter/chain.json"
```

The runner verifies the PDK revision, input hashes and LEF pair, then starts
from `counter.v` in each of `$attempt/1/build` and `$attempt/2/build`.
The sibling `submission/` directories contain the exact checker inputs.
Both runs verify the final DEF with OpenROAD and `klt equiv`. The first also
imports every intermediate DEF and checks every placed stage. The runner
publishes `counter/chain.json` only after verification and byte comparison.
It preserves the actual checker verdict, including an `unverified` verdict
when a gate or metric remains unverified. Per-command logs live under `build/logs/`
and `submission/logs/`.

## Inputs

Measured on 2026-12-31 on x86-64 Linux with rustc 1.101.0,
Yosys 0.67+post (`b8e7da6f40ae`), klt 0.10.14 and OpenROAD
`26Q3-1510-g6cb3f2b704`. OpenROAD and
the GF180 CTS RC settings came from
`openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`.
The PDK was `gf180mcuD` at open_pdks
`f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`. All stages used the
`gf180mcu_fd_sc_mcu7t5v0` library, the nominal technology LEF, and the
`tt_025C_5v00` Liberty (25 °C, 5.00 V).

| Input | SHA-256 |
|---|---|
| `libs.ref/gf180mcu_fd_sc_mcu7t5v0/techlef/gf180mcu_fd_sc_mcu7t5v0__nom.tlef` | `842b186318d53844561af4ec530b4e30d8ba519bcc58d512a363ef255acc7abd` |
| `libs.ref/gf180mcu_fd_sc_mcu7t5v0/lef/gf180mcu_fd_sc_mcu7t5v0.lef` | `47dadf84c21b20f558d043c36271632f07b1c2c2a595b118e2e1050ebb74349b` |
| `libs.ref/gf180mcu_fd_sc_mcu7t5v0/lib/gf180mcu_fd_sc_mcu7t5v0__tt_025C_5v00.lib` | `330aa9439255e3870ad7adfb987cd4d7bcfa7b6f9fb0cd0a712400e9bd80e38a` |
| `libs.tech/librelane/rules.openrcx.gf180mcuD.nom` | `d83a04ea28af9b74a097fb479bbab9ed52859a1e3428b33d3151cb5afae62ddf` |
| `libs.ref/gf180mcu_fd_sc_mcu7t5v0/gds/gf180mcu_fd_sc_mcu7t5v0.gds` | `024fdb3942ff4ebf7bce891443c5ff2a5052539a9583d6e864ba0d777d2ad64f` |
| `libs.tech/klayout/tech/gf180mcu.map` | `ac49b08c732c00945c054bce61a4d7f413f84887e0e4e1a66fd20018db2f5d28` |
| `libs.tech/librelane/gf180mcu_fd_sc_mcu7t5v0/tracks.info` | `935c5e4117b760249a971b322cf30ac475cc0fbaa8debddd0382de262ec81a30` |
| `scripts/checker/designs/counter/counter.v` | `acce0a4651d7055514ba1f7fe3059a4b55f84b538bbf692d95d85a74d6a9fdf4` |
| `scripts/checker/designs/counter/chain-gf180mcuD.json` | `7ec47bcad5c37f0598fc68aa64e8fae41d741664ad299fdbd33991c2a77221a7` |
| `flow/platforms/gf180/setRC.tcl` | `6be67945e3c76ffcb2d8bebd9c17c8996f9d40ce91d8cda2be00605e5ad90539` |

The `libs.ref/` and `libs.tech/` paths are relative to `gf180mcuD/`.
The `flow/` path is relative to the pinned OpenROAD-flow-scripts root.

## Physical implementation

| Stage | Measured result |
|---|---|
| Synthesis and floorplan | 8 flip-flops and 41 combinational cells, 1,242.48 µm². A 65.735 µm square die holds 13 rows of 99 `GF018hv5v_mcu_sc7` sites. The requested utilization was 40%, with a 5 µm core margin. |
| Tracks and pins | The platform grid uses a 0.28 µm offset and 0.56 µm pitch on Metal1–4, and 0.45/0.90 µm on Metal5. Assigned all 21 signal ports on Metal1 and Metal2. |
| Tap and placement | Two `filltie` cells per row at a maximum distance of 15 µm. Seed 1 reached overflow 0.0992 in 186 iterations. |
| CTS and fill | One `clkbuf_12` drove all eight clock sinks. CTS used Metal4 RC, 0.1439 ns input transition and the available `clkbuf_4/8/12` cells. 89 fillers occupied 631 sites. |
| Power | Each supply has 7 Metal1 rails, 4 Metal4/Metal5 straps and 46 vias. Rails are 0.6 µm wide. The 1.6 µm straps use a 27 µm pitch. `Via1_GEN_HH` through `Via4_GEN_HH` size each cut array to its crossing. |
| Signal routing | From `7-power.def`, with 7840 × 7840 DBU GCells at 2,000 DBU/µm. 2 coarse and 11 final detailed iterations. All 62 required net names and terminal counts match the powered DEF. Zero unjoined terminals, zero router violations, 1,897.185 µm router wirelength and 455 signal vias. |
| Independent DEF checks | OpenROAD imported `8-route.def` with 62 regular nets, 2 special nets and 814 connections. Placement passed, `check_power_grid` passed VDD and VSS, and `klt equiv` proved the final netlist equivalent to synthesis at induction depth 4. |

The 15 µm tap spacing follows the PDK's 5 V diffusion-to-tap limits. A
`clkbuf_16` occupies 50 sites, while the widest interval between taps holds
49. The recorded runs offered the three smaller buffers. CTS also filters
out candidates wider than every free run of their site when a narrower
candidate fits. [Fix for #346 (PR #348)](https://github.com/2AMLogic/ariadne-pnr/pull/348)

`route.json` retains 27 unverified or unsupported input-rule
diagnostics and 12 unused via definitions rejected
by the enclosure checks. `power.json` records 278
well-only pin contacts as unverified. The checker probes metal connectivity
and reports the well pins it sets aside.

## Layout, extraction and checker

`ariadne-gds` streamed the routes and special nets from `8-route.def`
using the GF180 drawing layers in `layer-map.json`. Its report counts
2,924 rectangles and 547 via instances. The complete checker GDS
comes from `klt place-and-route --from-def` on the same DEF with the
pinned cell GDS. Its 0.0005 µm database unit preserves the exact DEF
coordinates. `build/logs/merge.out` identifies the DEF hash, selected
LEFs, cell GDS and PDK layer map.

OpenRCX used `rules.openrcx.gf180mcuD.nom` and reported 62 nets,
265 resistance segments, 265 capacitors and 484 coupling capacitors.
The submitted SPEF contains 21 ports and 183 instance pins on their
respective nets. Independent OpenROAD readback found zero unannotated or
partially annotated drivers. `build/rcx.spef` retains the raw extraction. Only the
submitted copy's `*DATE` header is normalized.

| Checker gate | Result |
|---|---|
| `inputs_unchanged`, `def_netlist_agree`, `equivalence`, `placement_legal` | pass |
| `nets_routed`, `power_connected`, `antenna_ratios` | pass |
| `drc_clean` | pass. The curated `gf180mcu` deck checked 82 rules, skipped 0, and reported zero violations. It lists 7 layers without rules. |
| **Overall** | **pass** |

All nine checker metrics were measured. With a propagated 20 ns clock and
the submitted SPEF, setup WNS/TNS were 16.6127/0 ns and
hold WNS/TNS were -0.22891/-1.4 ns. Power was
449.2 µW at activity 0.1 and duty 0.5. The checker measured
1325.9008 µm² of cell area and 1955.565 µm of
DEF signal path length. Both max-capacitance and max-transition violation
counts were 0. Hold timing misses the constraint by 0.229 ns on the worst path.
[Hold repair](#hold-repair) closes it.

### Native GF180 DRC

For the separate open_pdks deck measurement, run in a shell with KLayout
installed. Exit 3 records findings.

```sh
PDK=gf180mcuD klt drc "$attempt/1/submission/output.gds" --engine klayout \
  --pdk gf180mcuD --deck gf180mcu --top counter --format json -o "$attempt/native-drc.json"
```

| Measurement | Result |
|---|---|
| Routed layout of 2026-12-31, native deck | 9 findings. Eight die-density rules (`DCF.1b`, `PL.8`, `M1.4` through `M5.4`, `MT.3`) each reported one. The layout has no dummy fill. `DBU` reported the exact 0.0005 µm output grid. |
| Historical **pre-route** layout, native deck | 30 findings on GDS assembled from `7-power.def` in [#345](https://github.com/2AMLogic/ariadne-pnr/pull/345). The 21 unwired signal pins accounted for 10 `M1.3` and 11 `M2.3` minimum-area findings. Eight density findings and one `DBU` finding made up the balance. |

The checker's curated deck used KLayout module 0.30.14 and deck
`sha256:0cfbff588151af5c5a11070418b5debef03c4b2ba72261c1d4ae0d7564c0b29d`. The native
`libs.tech/klayout/tech/drc/gf180mcu.drc` used standalone KLayout
0.30.12 and deck `sha256:e7c7d2597890cfcb4cf0e5312f5652051a119fb3e1cc1772a6e5c04594bc65d8`.

## Density fill

Eight of the nine native findings are density rules. With `--density-fill` the
runner adds dummy Metal1–5 and Poly2 to the merged GDS before the checker reads
it. **All eight density findings remain.** The manual's clearances to circuit
shapes on the same and the neighbouring layers leave too little room on this
small block. The [density fill page](density-fill.md) describes the command
and separates PDK rules from this request's own settings.

```sh
work=$(mktemp -d /tmp/ariadne-gf180-fill.XXXXXX)
python3 scripts/checker/gf180_counter.py --work "$work" --bin "$PWD/target/release" --density-fill
set -- "$work"/counter/chain-runs/attempt-*
attempt=$1
jq '{versions, check, density_fill, repeat}' "$work/counter/chain.json"
PDK=gf180mcuD klt drc "$attempt/1/submission/output.gds" --engine klayout \
  --pdk gf180mcuD --deck gf180mcu --top counter --format json -o "$attempt/native-drc.json"
```

Measured on 2027-01-02 on x86-64 Linux from commit `ce1f4cc` plus this
feature, with rustc 1.100.0, Yosys 0.67+post (`b8e7da6f40ae`), klt 0.10.14 and
OpenROAD `26Q3-1510-g6cb3f2b704`. The PDK, curated deck and native deck are
those named above. An unfilled run with the same tools and inputs is the
comparison.

### Density by layer

Percent of the 65.735 µm square layout, from `build/density-fill.json`. KLayout
region areas of the unfilled and filled GDS give the same densities.

| Layer | Rule | Before | After | Required | Rectangles | Most possible |
|---|---|---|---|---|---|---|
| Metal1 | `M1.4` | 21.522 | 25.132 | 30 | 39 | 25.872 |
| Metal2 | `M2.4` | 8.146 | 11.571 | 30 | 37 | 12.497 |
| Metal3 | `M3.4` | 5.362 | 15.174 | 30 | 106 | 18.322 |
| Metal4 | `M4.4` | 11.377 | 23.226 | 30 | 128 | 27.484 |
| Metal5 | `M5.4`, `MT.3` | 9.736 | 25.936 | 30 | 175 | 30.749 |
| Poly2 | `PL.8` | 10.126 | 10.126 | 14 | 0 | 10.126 |
| COMP | `DCF.1b` | 10.455 | 10.455 | 25 | 0 | 16.241 |

“Most possible” is an upper bound for rectangles of the manual's size at the
request's spacings to fill, circuit and keep-outs. It comes from
[`density_bound.py`](../scripts/checker/density_bound.py), which shares no code
with the fill command:

```sh
uv run --no-project --with klayout==0.30.14 --with scipy==1.18.1 \
  python scripts/checker/density_bound.py "$attempt/1/build/unfilled.gds" \
  scripts/checker/designs/counter/density-fill-gf180mcuD.json
```

### Native findings by rule

| Rule | Unfilled | Filled | Why it remains |
|---|---|---|---|
| `M1.4` | 1 | 1 | Cell metal and rails leave too few 2 µm squares 2 µm from the circuit (`DM.1`, `DM.3`) and 1 µm from Poly2 and Metal2 (`DM.4`–`DM.7`). No placement passes 25.872% |
| `M2.4` | 1 | 1 | The same rules around the signal wires and the metal above and below. No placement passes 12.497% |
| `M3.4` | 1 | 1 | The same. No placement passes 18.322% |
| `M4.4` | 1 | 1 | The same. No placement passes 27.484% |
| `M5.4`, `MT.3` | 1 each | 1 each | The same around the Metal4 wires and the straps. The bound of 30.749% is above the rule, so a denser placement is not ruled out. This greedy one finds no more room |
| `PL.8` | 1 | 1 | Dummy Poly2 stays 5 µm from Poly2 (`DPF.5`), 1 µm from the wells and Dualgate (`DPF.6a`, `c`, `d`) and 2 µm from Metal1 and Metal2 (`DPF.12`, `DPF.13`). No square fits |
| `DCF.1b` | 1 | 1 | COMP is added only under Poly2, so none is. 5 µm squares of dummy COMP alone could not pass 16.25% either |
| `DBU` | 1 | 1 | Not a density rule. The output keeps the 0.0005 µm grid of the DEF, and fill does not change it |
| All others | 0 | 0 | No spacing, width, off-grid or dummy-layer finding |

The native deck does not check `DM.4`–`DM.7`, `DPF.12` or `DPF.13`. A separate
KLayout measurement of the filled GDS found no fill nearer to a neighbouring
circuit layer than those rules allow, and no overlap. Without these clearances
Metal4 and Metal5 pass 30%, but on fill that the manual forbids.

On this block the density rules need more open area, from a larger die or a
looser route, or fill shapes other than the manual's squares.

### Checker, timing and repeatability

All eight gates pass on the filled GDS. The curated deck again checked 82 rules
with zero violations, and lists 12 layers without rules where the unfilled
layout has 7. The other five are the metal fill layers.

The DEF and the SPEF are byte-identical with and without fill, so all nine
metrics are too: setup WNS/TNS 16.6127/0 ns and hold WNS/TNS
-0.22891/-1.4 ns at `tt_025C_5v00`. **This does not measure the effect of fill
on timing.** OpenRCX extracts from the DEF, which has no fill in it.

Both runs wrote the same 31 artifacts. A KLayout comparison found that the
filled GDS differs from the merged one only by added shapes on the five metal
fill layers.

The counter contains neither GUARD_RING_MK (167/5) nor PLFUSE (125/5).
Repeating the flow with rustc 1.99.0 and the keep-outs for these markers
changed only the request digest. The filled GDS and density report also
matched their earlier versions with hold repair enabled.

| Artifact | SHA-256 |
|---|---|
| `build/density-fill-request.json` | `4d3cae60e15bf6ff9b6998cda884b6095b27fdedfc33d19033250eb954cb8853` |
| `build/unfilled.gds`, and `submission/output.gds` without fill | `658a53b4ad4f1ad2343716d2f6f55c8e548d9c852759ea4e65905cb8b1108380` |
| `build/density-fill.json` | `99825343551bd741e3ff344db08106d7b4bd9fef8e5f443176bc56901603ee12` |
| `submission/output.gds` | `d0a7c9ade2af4bff006822bd9943ce0d91ce1a8d2ada3dcd1fef4c0f41a34f05` |
| `submission/report.json` | `aecabd56ca595b7d97d830de611a9a627daf0dda87b55beebcd1efc7ab24e91f` |

The other artifacts have the digests of the [unfilled run](#compared-outputs).

### With hold repair

`--density-fill --hold-repair` fills the repaired layout. All eight gates pass,
the metrics are those of [hold repair](#hold-repair) alone, and both runs wrote
the same 37 artifacts. The native findings are the same nine.

| Layer | Before | After |
|---|---|---|
| Metal1 | 22.485 | 26.095 |
| Metal2 | 8.577 | 12.095 |
| Metal3 | 6.533 | 16.531 |
| Metal4 | 11.003 | 23.037 |
| Metal5 | 9.736 | 26.213 |
| Poly2 | 11.315 | 11.315 |

The upper bounds above were computed for the layout without hold repair only.

## Hold repair

Measured on 2027-01-02 with the tools, PDK and inputs above, except rustc
1.100.0.

```sh
work=$(mktemp -d /tmp/ariadne-gf180-hold.XXXXXX)
python3 scripts/checker/gf180_counter.py --hold-repair --work "$work" --bin "$PWD/target/release"
jq '{check, hold, repeat}' "$work/counter/chain.json"
```

| Measurement | Without repair | With `--hold-repair` |
|---|---|---|
| Hold WNS/TNS | -0.22891/-1.4 ns | **0.30347/0 ns** |
| Setup WNS/TNS | 16.6127/0 ns | **16.0143/0 ns** |
| `inputs_unchanged`, `def_netlist_agree`, `equivalence`, `placement_legal` | pass | pass |
| `nets_routed`, `power_connected`, `antenna_ratios`, `drc_clean` | pass | pass |
| Signal nets, unjoined terminals, router violations | 62, 0, 0 | 70, 0, 0 |
| Cell area | 1325.9008 µm² | 1519.0784 µm² |
| DEF signal path length | 1955.565 µm | 2089.075 µm |
| Power at activity 0.1 | 449.2 µW | 462.2 µW |

Both columns are `ariadne-check` metrics at `tt_025C_5v00` with a propagated
20 ns clock, zero input and output delays and the SPEF that OpenRCX extracted
from that column's routed DEF. No hold violation remains. This is one corner,
with no derating or clock uncertainty.

### The failing paths

The worst baseline path starts at the input port `rst` and ends at `_85_/D`. It
is an input-to-register path, as are the other seven: `rst` reaches each
flip-flop through one gate. With an input delay of zero, `rst` changes at the
ideal clock edge, while the edge itself takes 0.2225 ns through the clock
tree. On the worst path the data arrives at 0.0810 ns, and the register's
hold time of 0.0874 ns puts the required time at 0.3099 ns. All
register-to-output paths meet hold.

| Endpoint | Baseline routed hold slack (ns) | Placed hold slack given to the repair (ns) | Inserted cell | Repaired routed hold slack (ns) | Repaired routed setup slack (ns) |
|---|---:|---:|---|---:|---:|
| `_85_/D` | -0.228907 | -0.219604 | `_06__hold1` | 0.303588 | 17.273224 |
| `_83_/D` | -0.209273 | -0.210324 | `_00__hold1` | 0.378428 | 16.014330 |
| `_86_/D` | -0.195539 | -0.189825 | `_05__hold1` | 0.303473 | 17.569963 |
| `_84_/D` | -0.172704 | -0.186181 | `_07__hold1` | 0.383026 | 16.033432 |
| `_88_/D` | -0.153532 | -0.148022 | `_03__hold1` | 0.391273 | 16.619787 |
| `_82_/D` | -0.153286 | -0.149444 | `_01__hold1` | 0.391631 | 16.363134 |
| `_87_/D` | -0.147786 | -0.143049 | `_04__hold1` | 0.381656 | 17.038231 |
| `_81_/D` | -0.138973 | -0.133525 | `_02__hold1` | 0.382653 | 16.423725 |

`time-hold.tcl` reads the routed DEF and the submitted SPEF, and its worst
slacks agree with the checker's.

### The repair

The stage runs between CTS and fill. OpenSTA times `5-cts.def` under the
checker's constraints, with wires estimated from the placement by the pinned
`setRC.tcl` (`5LM_1TM`, typical). `ariadne-repair --hold-request` then inserts
the cells, and `5-hold.def` takes the place of `5-cts.def`. The
[settings](../scripts/checker/designs/counter/hold-gf180mcuD.json) ask for 50 ps
of hold slack, because the wires are not routed yet, and keep 1 ns of setup
slack. They offer `buf_1` and the four `dly*_1` cells. The delay bounds of each
are the extremes of its Liberty tables on both edges, for input transitions of
0.02–0.5 ns and loads of 1–20 fF.

Each endpoint got one `gf180mcu_fd_sc_mcu7t5v0__dlya_1`, bounded at 372.5 and
768.602 ps, and none was skipped. The cells fill 88 of the free sites and no
other component moved. Before routing, hold WNS went from -0.21960 to 0.31236 ns.
`hold.json` is the report, `hold-placed.json` has the slacks around the repair
and `hold-routed.json` those of the routed design.

### Compared outputs of the repair

Two builds from synthesis gave 34 byte-identical files, the routed DEF, both GDS
files and the submitted SPEF included. The files up to `5-cts.def` have the
digests of the table below.

| Artifact | SHA-256 |
|---|---|
| `build/5-hold.def` | `05554691cef9cf4e186d68dcfd6eb5ce63b1d657cda5c6ad13b676c275d35613` |
| `build/hold-request.json` | `96eedfd6ae02052657b31880cf1ea895abce945b51b18f46260161bf83736c08` |
| `build/hold-timing.json` | `47c6eb13c6172baac7d5cdd572ff47be0dbd6e96449c22270f1f202cc4937223` |
| `build/hold.json` | `b65ae22d9fe27f11f02fef56bc2743bf871d70cb10d3ca202ff41dad4915451d` |
| `build/hold-placed.json` | `432e9d1ee2391f4dc6b880ff65447eb5ecb6be55f83a2d59bd77db9318c4f748` |
| `build/hold-routed.json` | `3945002870ca00ebae5310b25522e724661f2efd5d45f8a3c31cb704fb44ceb2` |
| `build/6-fill.def` | `cd5033fdb00d86b134e9b467c555d924bffd8f82f72677f7aa1fa2f489ce9cc9` |
| `build/7-power.def` | `f3482af533225602f060b1424f1e80b0f8df1b14064b0165fb9da1ec3ca73360` |
| `build/8-route.def` | `81948072bb3e142c34e85b75701f36c9dc6b174ed5280f0ef44d5241dfac646c` |
| `build/route.json` | `ce92700cc5412979da0164546cf227202b162a7533b7868e1ddf6048405319de` |
| `build/final.v` | `f7241fae7d5aa1ded8fa14adc864c578185052b5da7d44c20241618f8864ceba` |
| `build/route.gds` | `b4203258d22b8a020444d116479da71c02e1980a45c8995b7eeca18a2a2cb5fa` |
| `submission/output.gds` | `908dd5f011636476036038bff2074c65d139752071458e42f1bc32d15d2110aa` |
| `submission/output.spef` | `a95123e8e42b2a112e8343478979f2ee4c94a4e01130767f84f04c5c283aaa80` |
| `submission/report.json` | `60a314a1da6723058664843da57f8d9f911a8f4d66acac34f044a5381e54b797` |

## Compared outputs

Both builds without hold repair produced the following SHA-256 digests. Paths
are relative to either numbered run directory. They were refreshed on 2027-01-02
at `7ec62cc`, after router fixes had changed the routed DEF, both GDS files and
the reports that describe them. The timing metrics and the SPEF stayed the same.

| Artifact | SHA-256 |
|---|---|
| `build/netlist.v` | `1dcf7d81998d3b112cc7b14154c0b7c14d4b4ab2b5ca9dc20cd2dff546ca86a0` |
| `build/1-floorplan.def` | `8d260c928ff4b87679c8885a15c4fc0281fa7b900e75ee5f2ce90e9491f6fbbf` |
| `build/floorplan.json` | `c070101007e69408faf7d7c60e757d8402ee729b24fb64b8c9db234319529028` |
| `build/2-pins.def` | `a6aa5274f8fdedd3d4132ea1f26fe32c0562429beb8fee4d62bdb038565c8970` |
| `build/pins.json` | `f758cbcfa97911cb0e033a87052247d0e2706580887bcff3c87663679d05095e` |
| `build/3-tap.def` | `611ec12e81601395f46872fc6aea9bf9e85f42a8d9f04688f27cb106d040b68f` |
| `build/tap.json` | `972032647a85a9ea6d05e6d847f15c19869b3f536952b7fd213f7cac5bd61ab4` |
| `build/4-place.def` | `c8971086f8abde7a66a1e6174aa7934ffdc27bd7e3c89082192e75c7f1921d8d` |
| `build/place.json` | `438711a35064da8df1bf3f80318261724a21a3888bf9096e6ba3ed68833cb104` |
| `build/cts-request.json` | `0cffc5f89ffc288f512d686a5136bd2556ed4be6d60cdf85c67628a0763be336` |
| `build/5-cts.def` | `862a6355d8072d91d4296dff77993beb8753f2174f5aa7c44895dad9b30d26a4` |
| `build/cts.json` | `66d1033bf5c57dd08578458f70a87aeaafb0232c3c9f556e44088eca92e325f9` |
| `build/6-fill.def` | `6360daa5c734575bd44515cfb884e703d8a4e42a018933abf646a7cc8c42a8bf` |
| `build/fill.json` | `76e3d9b7e18b09b8ac95da1d5f5f401cbbf9e53b869ed1264e9d492ea54a346b` |
| `build/power-request.json` | `2a5d4964c45d430e7fb5f3d2a9dcb9cc6e008d3d957416b038ef21e7e93a6374` |
| `build/7-power.def` | `b93051820d7018a74e42ccc5a0a854ceaceb824e6655a6ed52f47cdd9c73f54f` |
| `build/power.json` | `34461026e67871a3a03fd9344c36ac1d1151f7eb75cb7b7a33f55ef15108bba5` |
| `build/8-route.def` | `c3658f963e9e935a670ca241475b8516003c87dc4e8f663c0afc993b645ea53f` |
| `build/route.json` | `6a6ffce94312d9866d8a840d1c9aba7542c5d9c283507b4d30f903b47646bdbc` |
| `build/final.v` | `81bf413fb7e5570dbd1a09f40b170d53a0f221a7f10c88a4048fb8963a915328` |
| `build/verilog.json` | `1844ec6522875641ed9b4371f4fb075a657d62d3b295ac4e6daa553a4e716743` |
| `build/layer-map.json` | `2eaf5df16090296a4b568b3fc7563f360976560297b09e6b638be8d7da4d4153` |
| `build/route.gds` | `ca439fb8aa002ef2ec1b4465504a9c8f2708f0e1257ca3096586adffc3e02135` |
| `build/gds.json` | `7faf1fa90b897c2a6ed1c341b328c3d67f7b23bc77a7139bf59bda8483853d9f` |
| `submission/output.gds` | `658a53b4ad4f1ad2343716d2f6f55c8e548d9c852759ea4e65905cb8b1108380` |
| `submission/output.spef` | `15381673a59780ea380be25449e5ee568c4ea4ebbf1e7c85ef6cb4fa9ce49cb0` |
| `submission/request.json` | `047ee41aee4c851496053efb8192e0cb65560698fdd36ae6c3f71ac754bd27f9` |
| `submission/report.json` | `b00cf86320970d55f69e135c3343bc8551b80e10772a74cdf449d5fd5255f72d` |

## What the routed run exercised

- The LEF's zero track offsets left five terminals inaccessible. The floorplanner accepts the platform's per-axis `tracks.info`, including the pin-aligned GF180 offsets.
- A restricted portion of a mixed-layer guide could strand a terminal. On retry, the router can reach a parallel layer through an orthogonal layer where a track and a stop meet in the GCell. A long access stub must still stay inside its layer guide.
- The router may bridge a spacing notch from selected metal to a pin on the same net. The bridge must fit inside the guide and pass the joined conductor's clearance check.
- A corner contact between a via pad and a pin caused minimum-width markers. The router now checks the width across the join and can add a landing. It emits a bent DEF path inside the selected pad when a pin lies diagonally off the crossing. OpenRCX can then identify the terminal from the path.

The earlier pre-route run also exercised the following cases.

| Stage | Defect | Disposition |
|---|---|---|
| `ariadne-power` | `vias` took only fixed `VIA` names, so a cut array could not be sized to its crossing | added: a request may name a generate rule (`a_via_rule_gives_each_crossing_the_cut_array_that_fits_it` in `tests/power.rs`) |
| `ariadne-place` | With taps 15 µm apart the greedy legalizer filled the only runs wide enough for a flip-flop (29 sites) with narrow cells and failed | fixed: a further attempt takes the widest cells first (`a_wide_cell_that_comes_late_still_gets_the_only_run_that_holds_it` in `tests/legalize.rs`) |
| CTS request script | The Liberty and RC readers assumed SKY130 spellings | fixed in `cts.py` (`OtherLibraryStyle` in `test_cts.py`) |
| `ariadne-cts` | CTS could select a buffer too wide for every free run and then fail legalization | The run excluded `clkbuf_16`. [PR #348](https://github.com/2AMLogic/ariadne-pnr/pull/348) fixed [#346](https://github.com/2AMLogic/ariadne-pnr/issues/346). |

## LEF reader omissions

`lef_installed_pair` read all 229 macros from the cell LEF. It recorded 536
omitted statements, 75 in the technology LEF and 461 in the cell LEF.
Each count below applies to **each** keyword in its row.

| File | Context | Omitted keywords | Count each |
|---|---|---|---:|
| Technology | Library | `BUSBITCHARS`, `DIVIDERCHAR`, `PROPERTYDEFINITIONS`, `CLEARANCEMEASURE`, `USEMINSPACING` | 1 |
| Technology | Units | `CAPACITANCE`, `CURRENT`, `RESISTANCE` | 1 |
| Technology | Masterslice layer | `PROPERTY` | 2 |
| Technology | Routing layer | `MINWIDTH`, `SPACING` (the `RANGE` form), `DCCURRENTDENSITY`, `ACCURRENTDENSITY`, `CAPACITANCE`, `RESISTANCE`, `MINIMUMDENSITY`, `DENSITYCHECKWINDOW`, `DENSITYCHECKSTEP` | 5 |
| Technology | Cut layer | `PROPERTY`, `RESISTANCE`, `ACCURRENTDENSITY`, `DCCURRENTDENSITY` | 4 |
| Cells | Library | `NOWIREEXTENSIONATPIN`, `DIVIDERCHAR`, `BUSBITCHARS` | 1 |
| Cells | Macro pin | `SHAPE` | 458 |
