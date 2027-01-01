# Work Log

Chronological record of completed work in this repository, maintained by the Guide role.

Entries are grouped by date, newest first. Each entry references the merged PR or closed issue.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

## Archives

## Entries

### 2026-12-31

- **PR #352**: fix: size placed pins to the routing layer minimum area
- **Issue #351** (closed): ariadne-place-pins: size each pin shape to its layer's minimum AREA
- **PR #378**: Share the routed DEF extraction recipe with the SERV trial judge
- **PR #376**: refactor: consolidate generated DEF via rectangle arithmetic
- **PR #375**: test: inline the single-use Json::at_opt lookup into Json::at
- **PR #368**: test: share the DEF object builders between the CTS and repair fixtures
- **PR #374**: refactor(route): share signed rectangle gaps and widths
- **PR #373**: Share the legalization JSON writer for CTS and repair
- **PR #372**: Share the duplicate-field guard between LEF and DEF parsers
- **PR #370**: refactor(place): reuse Rect::shared_area for PARTIAL occupancy
- **PR #366**: refactor(score): resolve OpenROAD libraries once per layout
- **PR #369**: refactor: centralize measured OpenROAD calls in the checker
- **PR #367**: refactor(check): share disjoint-set bookkeeping for metal connectivity
- **PR #363**: fix: enforce the trial credit cap before forwarding completions
- **PR #361**: Tighten cut-turn accounting and pin the SERV trial papers
- **PR #359**: Route and verify the GF180MCU counter
- **PR #358**: docs: update the roadmap with verified counter flows
- **PR #353**: feat: route and verify the powered SKY130 counter
- **Issue #362** (closed): Reuse the routed DEF OpenRCX recipe in the SERV trial judge
- **Issue #327** (closed): Consolidate generated DEF via rectangle arithmetic
- **Issue #347** (closed): Inline the single-use Json::at_opt lookup in the flow tests
- **Issue #341** (closed): Share the DEF object builders between the CTS and repair test fixtures
- **Issue #360** (closed): Share signed rectangle gaps and widths between routing inputs and minimum-area patches
- **Issue #313** (closed): Write the shared legalization object once for CTS and repair
- **Issue #336** (closed): Share the duplicate-field guard between LEF and DEF readers
- **Issue #344** (closed): Reuse rectangle overlap for PARTIAL placement occupancy
- **Issue #364** (closed): Resolve OpenROAD scoring libraries once per layout
- **Issue #365** (closed): Share the measured OpenROAD invocation across checker experiments
- **Issue #338** (closed): Share disjoint-set bookkeeping for metal connectivity
- **Issue #357** (closed): Route the GF180MCU counter and verify it with ariadne-check
- **Issue #356** (closed): Bring ROADMAP.md and the README status line up to date with the engine on main
- **Issue #350** (closed): Run the whole engine chain, power grid and fill included, through ariadne-route on the SKY130 counter and get an ariadne-check pass

### 2026-12-30

- **PR #345**: Run and verify the full pre-route chain on the GF180MCU counter
- **PR #348**: Select clock buffers that fit between fixed obstacles
- **Issue #342** (closed): Run and verify the full pre-route command chain on the GF180MCU counter against OpenROAD and klt equiv
- **Issue #346** (closed): ariadne-cts: leave out buffers wider than every free run
- **Issue #193** (closed): Add timing-driven placement net weighting and gate buffering/sizing from chronos timing JSON

### 2026-12-29

- **PR #343**: fix: converge on all 62 SKY130 counter signal nets
- **PR #339**: feat(power): give each supply without a port a top-level pin on a strap
- **PR #340**: Reduce the counter's detailed-route violations with node history (partial, #321)
- **PR #333**: Add a detailed-placement pass that shortens wires after legalization
- **PR #337**: Run the pre-route flow on SERV with the engine's own commands
- **PR #335**: cts: connect new buffer supply pins to the design's supply nets
- **PR #332**: cts: bound the modeled clock transition during buffer insertion
- **PR #322**: fix(route): second routing attempt, pin tracks and same-net notch fill (#315)
- **PR #329**: Place and verify the counter on GF180MCU
- **PR #330**: docs: PicoRV32 SKY130 placement compared with OpenROAD
- **PR #320**: route: derive conflicts per used move so SERV-sized blocks fit
- **PR #319**: feat: check process antenna ratios on routed wiring
- **PR #318**: power: meet minimum AREA on via-stack layers
- **PR #312**: Reuse JSON field checks in stage request readers
- **PR #308**: route, check, lef: model LEF routing-layer minimum AREA
- **PR #311**: Consolidate bounded-list count serialization in metrics JSON
- **PR #310**: refactor: share exit handling across the DEF stage commands
- **Issue #321** (closed): Make detailed routing of the SKY130 counter converge
- **Issue #331** (closed): ariadne-power adds no top-level supply pin, so the flow's DEF has no supply terminal
- **Issue #324** (closed): Add a detailed-placement pass that shortens wires after legalization
- **Issue #323** (closed): Run the whole pre-route flow on SERV with the engine's own commands and check each stage with OpenROAD
- **Issue #334** (closed): ariadne-cts refuses a design that ariadne-power has wired
- **Issue #328** (closed): Enforce max_transition_ps clock-slew bounds during ariadne-cts buffer insertion
- **Issue #315** (closed): Find why detailed routing of the SKY130 counter does not converge, and route it
- **Issue #325** (closed): Take the counter from netlist to placement on the installed GF180MCU PDK
- **Issue #326** (closed): Place PicoRV32 on SKY130 with the engine and compare it with OpenROAD
- **Issue #316** (closed): Bound the detailed-routing graph by region so that SERV-sized blocks fit
- **Issue #317** (closed): Check process antenna ratios on routed wiring
- **Issue #303** (closed): power: via stacks leave intermediate-layer pads below the layer's minimum AREA
- **Issue #276** (closed): Reuse JSON field checks in stage request readers
- **Issue #301** (closed): Model LEF routing-layer minimum AREA rules in lef, check, and detailed-routing via-landing metal emission
- **Issue #269** (closed): Consolidate repeated bounded-list count serialization in metrics JSON
- **Issue #294** (closed): Share exit handling across the DEF stage commands
- **PR #309**: refactor: centralize DEF placement position lookup
- **PR #302**: CTS: buffer level by level when detour balance overloads every stage
- **PR #307**: refactor: share octilinear polygon edge validation across LEF and DEF
- **PR #293**: feat: add ariadne-gds to stream routed DEF wiring and vias to GDSII
- **PR #306**: fix: compare each net's guide with a move once per routing run
- **PR #305**: fix(route): negotiate away same-net spacing gaps, or report the net unrouted
- **PR #298**: Add ariadne-verilog: structural Verilog writer from DEF and LEF
- **PR #300**: feat(repair): model and repair max_transition with a pre-route Steiner RC slew estimate
- **PR #299**: feat: create a floorplan DEF from a mapped netlist and LEF
- **PR #289**: Limit the detailed-routing graph to the global-route guides and pin access regions
- **PR #297**: fix(route): ignore TRACKS across a layer's direction in coarse supply
- **PR #288**: Add an SG13G2-like fixture set and verify DEF round-trip and OpenROAD import
- **PR #292**: fix(route): open via neighbours for single-layer guides
- **PR #290**: fix(route): reach narrow pins with a via off the track
- **PR #291**: Insert well-tap cells before placement
- **PR #284**: fix(route): write one RECT patch per wire so OpenROAD DRC counts all attachment metal
- **Issue #270** (closed): Share DEF position extraction across routing, power, repair and placement consumers
- **Issue #282** (closed): CTS: balancing buffer delay with detour wire overloads every stage on a real SKY130 design
- **Issue #304** (closed): Share octilinear polygon edge validation across LEF and DEF
- **Issue #280** (closed): Add an ariadne-gds command to stream routed DEF wiring and vias to GDSII from a layer map
- **Issue #287** (closed): Guided detailed routing of the SKY130 counter stops at TooManyGuideChecks
- **Issue #285** (closed): route: same-net Metal1/Metal2 spacing gaps are reported as unverified and left in the routed DEF
- **Issue #295** (closed): Add an ariadne-verilog stage command and structural gate-level Verilog writer from DEF and LEF
- **Issue #296** (closed): Model and repair max_transition slew violations in ariadne-repair with Steiner RC slew estimation
- **Issue #192** (closed): Add track assignment and DRC-aware A* detailed router writing DEF 5.8 + ROUTED wiring
- **Issue #274** (closed): Create a floorplan DEF from a mapped netlist and LEF
- **Issue #271** (closed): Limit the detailed-routing graph to the global-route guides so SERV-sized blocks fit
- **Issue #277** (closed): route::supply rejects the non-preferred TRACKS of an OpenROAD floorplan DEF
- **Issue #281** (closed): Add an IHP SG13G2 fixture set and verify DEF round-trip and OpenROAD import parity
- **Issue #286** (closed): route: a net whose coarse route uses only its pin layer gets a guide closed to every other layer
- **Issue #267** (closed): route::inputs finds no access for 15 input pins of the 50-cell SKY130 block
- **Issue #272** (closed): Insert well-tap cells before placement
- **Issue #278** (closed): Routed DEF: OpenROAD DRC keeps only the last RECT patch of a wire, dropping attachment metal

### 2026-12-28

- **PR #279**: Add the ariadne-repair command for sizing and repeater insertion
- **PR #283**: Measure the SERV clock tree on SKY130 against OpenROAD with an outside timer
- **PR #266**: feat(legalize): fill empty row sites with filler cells (ariadne-fill)
- **PR #268**: fix(route): admit a real-PDK conflict build within a bounded probe budget
- **PR #263**: Generate supply rails and straps in the DEF
- **PR #265**: feat: place top-level pins on the die edge
- **PR #254**: feat: place the SERV floorplan with the engine, check it with OpenROAD
- **PR #264**: feat(route): derive a GCell grid when the input DEF has none
- **PR #257**: feat(route): read SPACINGTABLE, size the routing bins per layer, and run a SKY130 block through the engine
- **PR #256**: feat(cli): place, buffer and route a design from LEF and DEF files
- **PR #258**: feat(route): count special-net wiring and placed-cell obstructions in the supply
- **PR #249**: refactor(metrics): share one diagnostic-error renderer between MetricsError and GuidanceError
- **PR #246**: feat(cts): insert clock buffers bottom-up, legalize them and split the clock net
- **Issue #273** (closed): Add an `ariadne-repair` command for sizing and repeater insertion
- **Issue #275** (closed): Build the SERV clock tree on SKY130 and check its skew with an outside timer
- **Issue #259** (closed): Fill empty row sites with filler cells after placement
- **Issue #255** (closed): route::inputs exceeds its conflict-probe budget on a 50-cell SKY130 block
- **Issue #260** (closed): Generate supply rails and straps in the DEF
- **Issue #261** (closed): Place top-level pins on the die edge
- **Issue #251** (closed): Place SERV on SKY130 with the engine and check it with OpenROAD
- **Issue #262** (closed): Derive a GCell grid when the input DEF has none
- **Issue #252** (closed): Route a small SKY130 block end to end and judge it with ariadne-check
- **Issue #250** (closed): Add commands for placement, clock-tree buffering and routing
- **Issue #253** (closed): Count power wiring and placed-cell obstructions in the routing supply
- **Issue #248** (closed): Share one diagnostic-error renderer between MetricsError and GuidanceError
- **Issue #245** (closed): Insert clock buffers in the zero-skew tree and write the tree into the placed DEF

### 2026-12-27

- **PR #244**: test(check): refuse a fixture name allocated twice in one process
- **PR #243**: refactor(legalize): drop orphaned region APIs before the first release
- **PR #242**: checker: fail a change after a register and record the SERV gate changes klt equiv cannot reproduce
- **PR #240**: Iterate pin shape vertices without temporary vectors
- **PR #239**: Reuse the validated Chronos JSON document in electrical repair
- **PR #230**: feat(route): emit routed DEF from GCell guides and verify it independently
- **PR #235**: chore(release): set ariadne-pnr to 0.1.0 and check it packages with a downstream consumer
- **PR #226**: refactor(place): build the legalizer input model once per global placement
- **PR #229**: refactor(geometry): define the oriented macro-point transform once
- **PR #228**: refactor(def): own the DIEAREA bounds and the rectangular-ring rule
- **Issue #241** (closed): Two tests in tests/check.rs share the fixture name supply-short, so one reads the other's unedited DEF
- **Issue #236** (closed): Drop two orphaned region APIs from legalize before the first crates.io release
- **Issue #165** (closed): Checker: klt equiv rarely confirms a changed logic function on a real design, so equivalence is unverified rather than fail
- **Issue #231** (closed): Remove temporary vertex vectors from pin measurement and electrical repair
- **Issue #237** (closed): Reuse the validated Chronos JSON document in electrical repair
- **Issue #232** (closed): Remove per-net record copies when deriving detailed routing terminals
- **Issue #196** (closed): Emit and independently verify routed DEF from physical GCell guides
- **Issue #233** (closed): Publish the LEF/DEF reader to crates.io for pex
- **Issue #225** (closed): Reuse the legalizer input model during global placement
- **Issue #223** (closed): Simplify: one definition of the oriented macro-point transform (three on_component copies and a wasm variant)
- **Issue #224** (closed): Centralize DIEAREA bounds and rectangular-ring checks

### 2026-12-26

- **PR #222**: feat(repair): upsizing and repeater insertion for electrical violations
- **PR #220**: feat(place): enforce DEF partial placement blockage density limits
- **PR #221**: trials: confine the agent, meter it at the proxy, and run the one-hour pilot
- **PR #219**: feat(floorplan): place hard macros and fence soft modules before placement
- **PR #217**: feat(place): weight global placement by Chronos net criticality
- **PR #205**: Derive detailed tracks, pin access and obstacle checks from placed LEF/DEF
- **PR #185**: trials: protocol, harness and pilot of the agent place-and-route trial
- **Issue #215** (closed): Repair placement electrical violations with sizing and repeaters
- **Issue #191** (closed): Honor DEF BLOCKAGES (PLACEMENT and ROUTING) and component + HALO in place, legalize, and route
- **Issue #198** (closed): Enforce DEF partial placement blockage density limits
- **Issue #189** (closed): Add a soft-block and macro+fence rectilinear floorplan packer (sequence-pair + Stockmeyer shape curves)
- **Issue #214** (closed): Weight global placement by Chronos net criticality
- **Issue #195** (closed): Derive detailed tracks, pin access and obstacle checks from placed LEF/DEF
- **PR #213**: refactor(geometry): share the exact LEF-to-DEF DBU conversion
- **PR #212**: refactor(check): drain the tool pipes without boxing the readers
- **PR #210**: refactor(metrics): resolve DEF groups once per metrics report
- **PR #209**: refactor(lef): share one macro index across placement, metrics and supply
- **PR #206**: feat(route): derive obstacle-aware GCell track supply for global routing
- **PR #204**: feat(place): enforce DEF REGIONS (FENCE, inclusive, GUIDE) and GROUPS in placement and legalization
- **PR #203**: feat(legalize): honour placement blockages and fixed halos as keep-outs
- **PR #202**: Add a track-assigned A* detailed routing kernel with bounded negotiation
- **PR #201**: docs(agentic-eda): re-score ng45-bp_fe with the checker that reads + SHAPE
- **PR #190**: feat(place): compact placement, group cohesion and the metrics to measure them
- **Issue #211** (closed): Share exact LEF-to-DEF DBU conversion across metrics, legalization and routing supply
- **Issue #200** (closed): Remove boxed pipe readers from the checker subprocess runner
- **Issue #207** (closed): Resolve DEF groups once per metrics report
- **Issue #208** (closed): Share the LEF macro index used by placement, metrics and routing supply
- **Issue #199** (closed): Compute obstacle-aware GCell track supply for global routing
- **Issue #187** (closed): Enforce DEF REGIONS (FENCE and GUIDE) and GROUPS in global_place and legalize
- **Issue #197** (closed): Enforce hard and soft DEF placement blockages and fixed-macro halos
- **Issue #194** (closed): Route a detailed track/via graph with bounded A* negotiation
- **Issue #113** (closed): Re-score ng45-bp_fe with ariadne-check: the DEF reader now reads + SHAPE, but the record and evaluation still report the refusal
- **Issue #188** (closed): Add compact-subcore and group-cohesion placement for under-utilized fixed dies

### 2026-12-25

- **PR #186**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks
- **PR #184**: docs(lef): state the reference's SPACING block and MACRO order
- **PR #183**: Checker: verify from the DEF geometry that each net's wiring joins its pins, supplies included
- **PR #182**: checker: set supply nets aside, set stack.wells and re-run the baselines
- **Issue #3** (closed): Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks
- **Issue #120** (closed): Check the library SPACING block and the MACRO statement order against the published LEF/DEF reference
- **Issue #151** (closed): Checker: verify from the DEF geometry that each net's wiring joins its pins, supplies included
- **Issue #174** (closed): Checker baselines: timing and power metrics are unverified on both designs, and stack.wells is not yet used
- **Issue #127** (closed): layout_stats.py counts a + USE SIGNAL-only net as routed and a net's closing ; as a via
- **Issue #97** (closed): LEF reader refuses VERSION 5.6, so ariadne-check cannot read the Nangate45 cell LEF
- **PR #180**: feat(cts): zero-skew clock-tree kernel under Elmore delay
- **PR #179**: Add a negotiated-congestion global routing kernel on a capacity grid
- **PR #178**: Simplify: one helper for the three drc_summary.py invocations in score.py
- **PR #171**: fix(check): probe more than 20000 pin shapes and list why none were judged
- **PR #172**: feat(checker): pinned designs, OpenROAD baselines and seeded faults
- **Issue #176** (closed): Add a zero-skew clock-tree kernel: topology and deferred-merge embedding under Elmore delay
- **Issue #177** (closed): Add a negotiated-congestion global routing kernel on a capacity grid
- **Issue #175** (closed): Simplify: one helper for the three drc_summary.py invocations in score.py
- **Issue #169** (closed): Checker: a medium design exceeds the 20000 pin-shape probe limit, so klt_components judges nothing, and the reason is crowded out of the list
- **Issue #78** (closed): Add an independent open-source checker for finished place-and-route results
- **Issue #83** (closed): Checker: pinned designs, OpenROAD baselines, seeded faults and coverage limits
- **PR #166**: feat(check): set supply well shapes aside on request (stack.wells)
- **PR #170**: fix(check): measure sta metrics when only unused top-level ports are unaccounted for
- **PR #168**: fix(check): compare a [0:0] port as name[0] in connectivity
- **PR #167**: feat(def): read BLOCKAGES, REGIONS, GROUPS and component options
- **PR #161**: refactor(lef): remove the Omissions kind cap and unlisted()
- **PR #159**: refactor(def): nest ROW STEP inside its DO repetition
- **Issue #163** (closed): Checker: sky130 well pins (VPB/VNB on nwell/pwell) keep the layout check of nets_routed and power_connected unverified
- **Issue #164** (closed): Checker: an unused top-level port leaves all seven sta metrics unverified as spef_annotation_incomplete
- **Issue #162** (closed): Checker: a port declared [0:0] fails connectivity on a correct OpenROAD submission
- **Issue #152** (closed): Read DEF BLOCKAGES, REGIONS, GROUPS and component options instead of refusing the file
- **Issue #76** (closed): Remove the Omissions kind cap and unlisted(): the statement table already bounds the record, so the overflow cannot happen
- **Issue #74** (closed): Nest DEF Row step inside its DO repetition: the type allows partial STEP records that every reader must refuse
- **PR #158**: refactor(wasm): share the engine's top-level pin bounding box
- **PR #157**: Keep one USE keyword table per type
- **Issue #155** (closed): Remove ariadne-wasm's copy of the top-level pin bounding box: share the engine's
- **Issue #154** (closed): Keep one USE keyword table per type: remove the checker's copies of the DEF and LEF writer tables
- **PR #67**: feat: add Abacus row legalization and an independent placement verifier
- **Issue #2** (closed): Implement row/site Abacus standard-cell legalizer and deterministic JSON physical metrics (HPWL, density, RUDY congestion)
- **Issue #38** (closed): Implement Abacus row/site standard-cell legalization and independent placement verifier

### 2026-12-24

- **PR #149**: refactor(geometry): put the orientation maps on Orientation and drop the ariadne-wasm copies
- **PR #94**: fix(check): honour DEF bus bit characters and set supplies aside
- **PR #148**: feat(agentic-eda): measure the five open items of #77
- **PR #147**: docs(agentic-eda): re-run the checker that reads GCELLGRID on the bp_fe records
- **PR #143**: refactor(check): consolidate the tool availability and version-pin check
- **PR #145**: fix(agentic-eda): rewrite a waveform wherever it sits, and survive a None slack
- **PR #144**: refactor: remove the duplicate JSON writer in ariadne-wasm
- **PR #142**: refactor(check): remove the unused check::METRICS constant
- **Issue #146** (closed): Remove ariadne-wasm's copies of the orientation math and keyword table: expose them on ariadne_pnr's Orientation
- **Issue #86** (closed): Checker: a DEF bus-bit or power-net convention turns a correct submission into a fail
- **Issue #140** (closed): Agentic-EDA: DRC, timing calibration, baselines and ASAP7 gaps left after #77
- **Issue #136** (closed): Agentic-EDA scores: the committed ariadne_check records predate the GCELLGRID reader
- **Issue #134** (closed): Consolidate the six copies of the tool availability and version-pin check in ariadne-check
- **Issue #132** (closed): Agentic-EDA scorer: waveform ordering escapes the constraints rewrite guard, a None slack crashes compare.py, and one area figure in the report is overstated
- **Issue #137** (closed): Remove the duplicate JSON writer in ariadne-wasm and reuse the ariadne-pnr writer
- **Issue #139** (closed): Remove the unused check::METRICS constant: a second copy of the metric list that nothing checks
- **PR #128**: feat: score the other twelve Agentic-EDA layouts at Table 3's clock
- **PR #125**: fix: source env.sh before ariadne-check in the layout scorer
- **PR #138**: fix: read a routing path's RECT in the layout scanner
- **PR #135**: fix(agentic-eda): correct the layout scanner's via and unrouted-net counts
- **Issue #77** (closed): Score the 14 published Agentic-EDA layouts with open tools
- **Issue #117** (closed): score.py runs ariadne-check without openroad on PATH, so placement_legal is always unverified
- **Issue #131** (closed): layout_stats.py cannot read a routing path's RECT, so any DEF using it reports no wirelength
- **PR #129**: fix: read routed points with a third value in the layout scanner
- **PR #130**: feat(def): read and write GCELLGRID statements
- **PR #123**: fix: digest the merged GDS by its content instead of its bytes
- **Issue #116** (closed): scorer reads 0 mm of wire from asap7-black_parrot: routed points with a third value are skipped
- **Issue #122** (closed): DEF reader refuses GCELLGRID, so ariadne-check cannot read the flow's own bp_fe DEF
- **Issue #81** (closed): Checker: placement, routing, power and DRC gates on a finished DEF
- **Issue #119** (closed): Merged GDS digest changes between identical scoring runs, so the record's merged_gds_sha256 identifies nothing
- **PR #121**: feat(check): judge where a layout's wiring reaches with klt components
- **PR #114**: feat(lef): read version 5.6, the library SPACING block and macros in any statement order
- **PR #115**: fix: count electrical violators and derive the DEF unit in the scorer
- **Issue #96** (closed): Fix two latent defects in the Agentic-EDA scorer before scoring the other 12 layouts
- **PR #111**: fix: expand DEF ( * pin ) connections in the checker and metrics
- **PR #110**: feat(check): record KLayout engine versions, exercise deck_file
- **PR #90**: feat: add placement, routing, power and DRC gates to the checker
- **Issue #99** (closed): Expand DEF ( * pin ) connections in def_netlist_agree and metrics
- **PR #108**: fix(check): say why no scratch directory could be made in prose
- **PR #106**: docs(check): say any non-ff state group leaves equivalence unverified
- **Issue #103** (closed): Checker: the scratch-directory failure message still renders a Rust Option
- **Issue #105** (closed): Checker rustdoc: 'what the verdict does not cover' omits statetable and bank cells
- **PR #104**: fix(check): read ff_bank and latch_bank Liberty groups as state
- **PR #102**: fix(check): say tool versions in prose and bound klt sta report text
- **Issue #100** (closed): Checker: ff_bank / latch_bank cells read as stateless, so sequential_cells passes a changed function
- **Issue #92** (closed): Checker: a report message renders an Option, and klt sta text skips the output bound

### 2026-12-23

- **PR #98**: fix(check): count Liberty bus and bundle pins as signal pins
- **PR #95**: feat: score Agentic-EDA bp_fe layouts with pinned open tools
- **PR #91**: feat(check): fill the checker's nine metrics from DEF, LEF and klt sta
- **Issue #88** (closed): Checker: a Liberty cell with only bus pins reads as physical-only, so a placed one the netlist lacks passes
- **Issue #82** (closed): Checker: timing, power, area, wirelength and electrical metrics
- **PR #89**: fix(check): number bus bits as the netlist declares them
- **PR #84**: feat: add ariadne-check, the place-and-route submission checker
- **Issue #87** (closed): Checker: a bus not numbered from 0 turns a correct submission into a fail
- **Issue #80** (closed): Checker: command, JSON report, and input, netlist and equivalence gates
- **PR #75**: refactor: remove the redundant RUDY deduplication mode
- **PR #72**: refactor: share one Orientation type between LEF and DEF front ends
- **PR #71**: fix: reject duplicate LEF names in writing and metrics
- **Issue #73** (closed): Remove metrics::Deduplication: its Partial variant is unreachable and documents double counting that is now an error
- **Issue #70** (closed): Refuse repeated site and macro names in an in-memory Technology in the LEF writer and the metrics
- **Issue #69** (closed): Remove the duplicate LEF Orientation enum: share one orientation type between the LEF and DEF front ends

### 2026-12-22

- **PR #65**: feat: read open-PDK cell LEF headers, pin statements and classes
- **Issue #57** (closed): Read complete open-PDK cell libraries and verify three installed LEF pairs
- **Issue #53** (closed): Read the LEF files the open PDKs ship: separate cell LEF scale and standard statements outside the modelled subset
- **PR #64**: fix: reject non-integer cut counts in routing-layer LEF MINIMUMCUT
- **Issue #63** (closed): Reject fractional cut counts in routing-layer LEF MINIMUMCUT statements
- **PR #61**: docs: clarify which density evaluation errors carry slice and index
- **Issue #60** (closed): Document unindexed numerical range errors from placement density evaluation
- **PR #62**: feat: read open-PDK technology LEF rules and report omissions
- **Issue #56** (closed): Read open-PDK technology LEF rules and report omitted statements
- **PR #59**: feat: add electrostatic placement density and its energy gradients
- **Issue #54** (closed): Add an electrostatic density kernel with a self-contained DCT Poisson solve and exact gradients
- **PR #58**: feat: load cell LEF macros against a parsed technology
- **Issue #55** (closed): Load cell LEF macros at the technology database scale
- **PR #52**: docs: give Steiner preprocessing cost in total input points
- **Issue #51** (closed): Document Steiner preprocessing cost for nets with coincident pins
- **PR #50**: feat: report exact and heuristic Steiner wirelength per net
- **Issue #48** (closed): Add rectilinear Steiner wirelength estimates to the metrics report
- **PR #46**: feat: add weighted-average wirelength kernel with exact gradients
- **Issue #45** (closed): Add a weighted-average wirelength kernel with exact gradients
- **PR #42**: Bump Repo Skills 0.29.27 -> 0.29.29

### 2026-12-21

- **PR #44**: docs: write the roadmap

### 2026-12-20

- **PR #40**: feat: add JSON metrics evaluator for wirelength, density and RUDY
- **PR #36**: test: fix SKY130-like fixture pins and vias so OpenROAD reads it
- **Issue #39** (closed): Implement deterministic JSON physical metrics for HPWL, bin density, displacement and RUDY congestion
- **Issue #34** (closed): Fixture sets round-trip in ariadne but an OpenROAD read rejects their topology
- **Issue #1** (closed): Add licence gate and clean-room LEF 5.8 / DEF 5.8 physical design parser, data model, and round-trip writer
- **PR #33**: feat: read, write and validate DEF 5.8 vias and routed wiring
- **Issue #10** (closed): Round-trip DEF 5.8 routes and verify the combined LEF/DEF front end
- **PR #32**: fix: match LEF keywords in any ASCII case
- **Issue #22** (closed): LEF reader rejects lowercase and mixed-case LEF 5.8 keywords
- **PR #31**: fix: read a DEF pin status written ahead of its pin-level geometry
- **Issue #29** (closed): DEF reader refuses a pin-level placement that precedes or lacks its geometry
- **PR #25**: feat: read and write LEF macro abstracts in exact database units
- **Issue #7** (closed): Handle LEF 5.8 macro abstracts, pins, and obstructions
- **PR #28**: feat: read and write DEF pins and net connectivity
- **PR #27**: docs: align crate description and doc with the LEF/DEF surface
- **Issue #9** (closed): Preserve DEF 5.8 pins and net connectivity
- **Issue #24** (closed): ariadne-pnr crate doc and description drift from the implemented surface (DEF 5.8, lib.rs:1)
- **PR #23**: docs: describe the implemented LEF surface in the crate description
- **PR #21**: feat: read and write LEF vias and generated via rules
- **PR #19**: feat: read and write DEF floorplans in exact database units
- **PR #20**: fix: require END LIBRARY and unique names in the LEF reader
- **Issue #16** (closed): ariadne-pnr crate description still says "no functionality yet"
- **Issue #6** (closed): Handle LEF 5.8 VIA and VIARULE GENERATE definitions
- **Issue #8** (closed): Read and write DEF 5.8 headers, floorplan geometry, and components
- **Issue #15** (closed): Reject missing END LIBRARY and duplicate layer or site names in the LEF reader
- **PR #14**: feat: read and write LEF technology in exact database units
- **PR #13**: chore: gate CI on dependency licences and spec-route isolation
- **Issue #5** (closed): Add exact DBU geometry and LEF 5.8 units, sites, and layers
- **Issue #4** (closed): Enforce the clean-room licence boundary in Cargo and CI

### 2026-12-19


