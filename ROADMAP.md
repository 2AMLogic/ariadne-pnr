# Roadmap

Updated on 2027-01-02 with hold repair of the GF180MCU counter.

Ariadne takes a mapped Verilog netlist and LEF through floorplanning,
placement, clock-tree synthesis (CTS), power-grid generation and routing.
The 8-bit counter has passed all eight `ariadne-check` gates on both
SKY130 and GF180MCU.
[SKY130 counter (PR #353)](https://github.com/2AMLogic/ariadne-pnr/pull/353) ·
[GF180MCU counter](docs/counter-gf180mcu.md)

## Current work

- **Prepare the confined SERV trial.** The operator approved a 24-hour run
  after the trial harness tightens its credit accounting for interrupted
  turns and pins the papers available to the agent.
  [Issue #79](https://github.com/2AMLogic/ariadne-pnr/issues/79)
- **Maintenance proposals** include retiring the `place_route` example now
  that the placement and routing commands cover it.
  [Issue #354](https://github.com/2AMLogic/ariadne-pnr/issues/354)

## What has run

| Design and inputs | Recorded result |
|---|---|
| 8-bit counter on installed SKY130 | All 64 signal nets routed after CTS, fill and power. Two runs from synthesis produced identical routed DEF, GDS, SPEF and checker reports. All eight gates passed. [Run and reproduction command](docs/sky130-block.md#powered-and-routed-counter-350) |
| 8-bit counter on installed GF180MCU | All 62 signal nets routed. Two builds produced 28 identical artifacts, including routed DEF, GDS, SPEF and checker reports. All eight gates passed. The separate native DRC deck reported nine findings. Opt-in hold repair moved routed hold WNS from -0.229 to 0.303 ns with all gates passing. Opt-in density fill raises the metal densities but clears none of the nine within the manual's clearances. [Run and reproduction command](docs/counter-gf180mcu.md) |
| SERV and PicoRV32 on SKY130 | SERV reached a powered DEF with placement, supply and equivalence checks. PicoRV32 has a placement comparison against OpenROAD. [SERV run](docs/pre-route-serv-sky130.md) · [PicoRV32 run](docs/placement-picorv32-sky130.md) |

Of the four synthetic fixture sets, SKY130-like and SG13G2-like are OpenROAD
import references. The GF180-like and ASAP7-like fixtures exercise DEF pin
polygons, which the recorded OpenROAD version rejects on import.
[Fixture checks](ariadne-pnr/README.md#openroad-import-check) ·
[Polygon coverage](ariadne-pnr/README.md#polygons-in-vias-and-pins)

## Where the five-step plan stands

1. **Front end.** The LEF/DEF 5.8 readers and writers handle the geometry,
   connectivity and routed wiring used by the flow. The reader shipped in
   `ariadne-pnr` 0.1.0. [Front-end scope](https://github.com/2AMLogic/ariadne-pnr/issues/1) ·
   [Published crate](https://crates.io/crates/ariadne-pnr/0.1.0)
2. **Metrics and legalization.** Rectilinear Steiner wirelength estimates
   joined HPWL, density and RUDY before the global placer landed. The Abacus
   row/site legalizer and independent placement verifier landed together.
   [Steiner estimates (#48)](https://github.com/2AMLogic/ariadne-pnr/issues/48) ·
   [Legalizer and verifier for #38 (PR #67)](https://github.com/2AMLogic/ariadne-pnr/pull/67)
3. **Placement and timing inputs.** The Nesterov global placer hands its
   result to the legalizer. It can weight nets by criticality from Chronos,
   and post-placement electrical repair can size gates or insert repeaters.
   A hold pass inserts delay cells from STA slacks.
   The checker reads Liberty cell, pin and sequential-state declarations
   and takes a submitted SPEF for timing analysis.
   [Global placer (#3)](https://github.com/2AMLogic/ariadne-pnr/issues/3) ·
   [Timing guidance (#214)](https://github.com/2AMLogic/ariadne-pnr/issues/214) ·
   [Repair (#215)](https://github.com/2AMLogic/ariadne-pnr/issues/215) ·
   [Checker inputs](docs/checker.md)
4. **CTS.** Deferred-merge embedding constructs the clock tree under the
   Elmore delay model. The buffering pass inserts and legalizes clock buffers
   and writes the split clock nets into the DEF.
   [Clock-tree kernel (#176)](https://github.com/2AMLogic/ariadne-pnr/issues/176) ·
   [Buffer insertion (#245)](https://github.com/2AMLogic/ariadne-pnr/issues/245)
5. **Routing.** Negotiated-congestion global routing produces guides for the
   detailed A* track-and-via router. The flow writes signal wiring into the
   DEF and reports unjoined terminals and routing violations.
   [Global router (#177)](https://github.com/2AMLogic/ariadne-pnr/issues/177) ·
   [Detailed router (#194)](https://github.com/2AMLogic/ariadne-pnr/issues/194) ·
   [Routed DEF (#196)](https://github.com/2AMLogic/ariadne-pnr/issues/196)

The [project plan](README.md#the-plan) targets external verification across
SKY130, GF180MCU, IHP SG13G2 and ASAP7. The [contribution rules](CONTRIBUTING.md)
govern use of published specifications and external tools.

## Open direction questions

- After the GF180MCU counter, which design and PDK should get the next
  full-chain checker run?
- Should the GF180-like and ASAP7-like fixtures also become OpenROAD import
  references, and if so, how should they retain their polygon coverage?
