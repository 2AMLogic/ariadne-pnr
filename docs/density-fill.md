# Density fill

`ariadne-density-fill` adds unconnected dummy rectangles to the merged GDSII
layout of a routed design until each selected layer reaches its target
density. It is a separate, opt-in step. No other command calls it, and the
GF180MCU counter runner uses it only with `--density-fill`.

```sh
cargo run --release -p ariadne-pnr --bin ariadne-density-fill -- \
  --lef tech.lef --lef cells.lef --def routed.def --gds merged.gds \
  --request scripts/checker/designs/counter/density-fill-gf180mcuD.json \
  --gds-out filled.gds --output density-fill.json
```

`--gds` takes the full layout, cells included. The structure named after the
DEF design must be a top structure, so no other may place it. The DEF gives the
die, the placed macros and the blockages, and the LEF gives the macros'
obstructions. The output is the input stream with rectangles added at the end
of the top structure. All other bytes stay the same. The exit status is 0 when the files are written, **with or
without a shortfall**, 1 when an input is refused, 2 for a usage error and 3
when an output cannot be written.

## Request

The request is an `ariadne-pnr/density-fill-request/1` JSON document. Lengths
are whole **nanometres** and multiples of `grid_nm`. Densities are **percent**
of the layout extent. A GDSII pair is `[layer, datatype]`. Unknown and missing
keys are errors. Only `support` may be left out. A `density_fill::Request`
built in Rust passes the same checks when `fill` takes it.

| Key | Meaning |
| --- | --- |
| `grid_nm` | The manufacturing grid of every added corner |
| `layers` | The selected layers, 1 to 64. A layer not listed gets no fill |

Each entry of `layers` has these keys. `support` takes the ones marked S.

| Key | | Meaning |
| --- | --- | --- |
| `layer` | S | The LEF and DEF layer name, used to find `OBS` and `BLOCKAGES`. A name that neither file uses finds none and is not an error |
| `drawn` | S | The pairs that hold circuit shapes |
| `fill` | S | The pair that takes the fill. Shapes already on it count as fill |
| `width_nm`, `height_nm` | | The size of every rectangle |
| `offset_nm` | | `[x, y]` of the first rectangle from the lower left of the area open to fill |
| `spacing_nm` | S | Least distance from fill to fill |
| `circuit_spacing_nm` | S | Least distance from fill to `drawn` |
| `obstruction_spacing_nm` | S | Least distance from fill to LEF `OBS` and DEF `BLOCKAGES`. A blockage's own greater `SPACING` wins. `SLOTS` blockages do not count |
| `edge_spacing_nm` | S | Least distance from fill to the die edge |
| `keepouts` | S | `{gds, spacing_nm}` for each other pair to stay away from |
| `target_pct` | | The density to reach |
| `max_pct` | S | The density that fill may not pass |
| `support` | | A second rectangle under each one, on another layer |
| `inset_nm` | only S | How far the support rectangle lies inside, on every side |

## Result

The density of a layer is the area that `drawn` and `fill` cover together,
with overlaps counted once, over the bounding box of the whole layout. This is
how the GF180MCU deck measures it. Fill stays inside both the die and that
box, so it never changes the area it is measured over. A layout that covers
only part of its die is filled only there. Placement is greedy from the bottom
of that area. Beside a slanted side that leans away it tries every grid step,
up to 100,000 rows for each layer and evenly spaced ones past that. If more
places are legal than the target needs, the command spreads its choice evenly
over them.

The `ariadne-pnr/density-fill/1` report gives the SHA-256 of both streams, the
layout's extent as `extent_um`, and for each layer:

| Field | Meaning |
| --- | --- |
| `before`, `after` | `area_um2` and `density_pct` |
| `target_pct`, `max_pct` | As requested |
| `rectangles` | How many were added |
| `legal_rectangles` | How many places the search found. Zero when none was needed |
| `result` | `already_met`, `reached` or `shortfall` |
| `shortfall_pct` | Target less `after`, in percent of the extent, or zero |
| `limit` | For a shortfall: `legal_space`, `max_density` or `support_max_density` |
| `support` | The same measurements for the support layer, or `null` |

`legal_space` means this search found no more room. It does not prove that
none exists. [`density_bound.py`](../scripts/checker/density_bound.py)
computes an independent upper bound for that question.

The command refuses layouts it cannot measure exactly:

- A placement that is magnified or not at a multiple of 90°.
- A path on a pair the request names that has round ends, diagonal segments or
  an odd width, that ends inside its own bend, or that is shorter than its
  negative extensions. On any other pair such a path, or a `NODE`, is refused
  only where it may reach past every other shape, because readers would then
  disagree about the extent.
- A layout in which another structure places the one named after the DEF design.
- A database unit that is not a whole fraction of a micron, beyond the rounding
  of an eight-byte real. Coordinates would drift off the grid.
- A `BOUNDARY` that is not a closed ring of at least four points, a `BOX` that
  is not a closed rectangle, or a path, `NODE` or label without its points, on
  any pair. Readers drop or complete such shapes in different ways.
- An extent without area, such as an empty top structure or a lone label.
- More than 20,000,000 placements and selected shapes once flattened.
- More than 4,000,000 legal places for one layer, whatever its target. Larger
  rectangles or spacings give fewer.

## GF180MCU settings

[`density-fill-gf180mcuD.json`](../scripts/checker/designs/counter/density-fill-gf180mcuD.json)
fills Metal1–5 and Poly2 for the `gf180mcuD` stack. Two sources set its limits:

- The GF180MCU design manual: [13.1 dummy COMP](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_13_1.html),
  [13.2 dummy Poly2](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_13_2.html),
  [13.3 dummy metal](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_13_3.html),
  and the coverage rules in [7.8 Poly2](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_07_08.html),
  [7.14 Metaln](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_07_14.html) and
  [7.16 MetalTop](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_07_16.html). Read on 2027-01-02.
- The KLayout deck of open_pdks `f6eeac7dad085ffcc829ccfd721f7b4ce39edcf7`
  under `gf180mcuD/libs.tech/klayout/tech/drc/`. See `generic_layers.rb` and
  the files `density.rb`, `dummy_metal.rb`, `dummy_poly2.rb`, `dummy_comp.rb`,
  `guard_ring.rb` and `efuse.rb` in `rule_decks/`.

### PDK requirements

| Setting | Metal1–5 | Poly2 | COMP under Poly2 |
| --- | --- | --- | --- |
| Drawn and fill pairs | 34, 36, 42, 46, 81: `/0` and `/4` | 30/0, 30/4 | 22/0, 22/4 |
| Rectangle | 2.0 × 2.0 µm (`DM.1`, manual only) | 5.6 × 5.6 µm (`DPF.1`, size in manual only) | 5.0 × 5.0 µm (`DCF.1c`, manual only), 0.3 µm inside the poly (`DPF.1`) |
| Fill to fill | 0.98 µm (`DM.2b`) | 1.1 µm (`DPF.2b`) | 1.9 µm (`DCF.2b`) |
| Fill to circuit | 2.0 µm (`DM.3`) | 5 µm to Poly2 (`DPF.5`), 3.2 µm to COMP (`DPF.4`) | 3.5 µm to COMP (`DCF.4`), 1.5 µm to Poly2 (`DCF.5`) |
| Circuit layers above and below | 1 µm, no overlap (`DM.4`–`DM.7`, manual only). The layer below Metal1 is Poly2 | 2 µm to Metal1 and Metal2 (`DPF.12`, `DPF.13`, manual only) | none |
| Nwell, LVPWELL, Dualgate | none | 1 µm (`DPF.6a`, `c`, `d`) | 1.3 µm (`DCF.6a`, `c`, `d`) |
| DNWELL | none | 2 µm (`DPF.6b`) | 4 µm (`DCF.6b`) |
| RES_MK, NDMY | none | 19.7, 29.7 µm (`DPF.8`, `DPF.11`) | 3.5, 3.5 µm (`DCF.8a`, `DCF.11a`) |
| IND_MK | none | 3 µm (`DPF.14`) | 3 µm (`DCF.12`) |
| PMNDMY, MTPMARK | 6, 6 µm (`DM.8`) | 8, 3 µm (`DPF.19`, `DPF.16`) | none |
| FuseTop, POLYFUSE, FUSEWINDOW_D, OTP_MK | 6 µm (`DM.8`) | none | none |
| GUARD_RING_MK (167/5) | 10 µm (`GR.2`) | 10 µm (`GR.2`) | inside Poly2 |
| PLFUSE (125/5) | Metal1 and Metal2 must stay outside (`EF.18`, `EF.19`) | none | none |
| Pad | none | 6.7 µm (`DPF.9`) | 7 µm (`DCF.9`, a guideline) |
| Least density, whole layout | 30% (`M1.4`–`M5.4`, `MT.3`) | 14% (`PL.8`) | 25% (`DCF.1b`) |
| Greatest density | none published | none published | 70% (`DCF.1d`) |

The pinned deck has its checks for `DM.4`–`DM.7`, `DPF.12` and `DPF.13`
commented out, so a clean native run does not show that fill obeys them. The
request applies them as `keepouts` on the neighbouring drawn pairs.

The deck combines drawn and dummy shapes for Metal1–5 and Poly2, so the
guard-ring and fuse rules apply to fill too. PLFUSE (125/5) and POLYFUSE
(220/0) are separate markers with different rules.

The deck maps Metal5 to top metal in the five-metal stack, so Metal5 answers
both `M5.4` and `MT.3`. The manual asks for metal coverage **above** 30%. The
deck flags coverage below 30%.

### Choices of this request

These values are not PDK limits. Change them freely.

| Setting | Value | Reason |
| --- | --- | --- |
| `grid_nm` | 5 | The deck's off-grid check |
| `target_pct` | 30.5 metal, 14.5 Poly2 | A margin over the rule |
| `max_pct` | 60 for metal and Poly2 | A guard only, since the PDK publishes no maximum |
| `edge_spacing_nm` | 490 metal, 550 Poly2, 950 COMP | Half the fill spacing, so that two filled blocks can abut |
| `obstruction_spacing_nm` | 2000, 5000, 3500 | The circuit spacing of the layer |
| Metal1 and Metal2 keep-out from PLFUSE | 5 nm | One grid step prevents contact. The deck checks exclusion without specifying a distance |
| Keep-out from 34, 36, 42, 46, 81: `/5` | 2000 | The `Metaln_BLK` place-and-route blockages of [section 4.1](https://gf180mcu-pdk.readthedocs.io/en/latest/physical_verification/design_manual/drm_04_1.html). No fill rule names them. The request treats them like the same metal's LEF `OBS` and DEF `BLOCKAGES`, so a blockage that is only in the GDS counts too |
| `offset_nm` | 0.5 µm on Metal2 and Metal4 | Consecutive layers start apart, after `DM.9` |

### Rules this fill does not apply

- **Drawing pitch and stagger** (`DM.2a`, `DM.10`, `DCF.2a`, `DCF.3`, `DPF.2a`,
  `DPF.3`): the manual's array pitch is wider than its DRC spacing. This fill
  uses the DRC spacing and no stagger. The deck checks neither.
- **Scribe line** (`DCF.7a`, `DPF.7`): the distance to the edge of a chip. The
  request is for a block.
- **Local density**: the manual suggests checking metal in 200 µm windows. The
  command and the deck measure the whole layout.
- **Active fill**: the dummy COMP exists to support Poly2. The command does not
  add COMP to satisfy `DCF.1a` or `DCF.1b`.

Fill is not in the DEF, so extraction from the DEF does not see its
capacitance. Timing from such a SPEF describes the unfilled wires.

## Tests

```sh
cargo test -p ariadne-pnr --test density_fill
```

The tests read the emitted GDSII with a reader of their own, count covered
100 nm cells and measure distances between rectangles. The GF180MCU tests
measure fill against adjacent layers, blockages, GUARD_RING_MK and PLFUSE. The
[GF180MCU counter](counter-gf180mcu.md#density-fill) is the measured run.
