# Roadmap

`ariadne-pnr` is a from-scratch, MIT-licensed Rust physical implementation
engine: a LEF/DEF data model, legalization, analytical global placement,
clock-tree synthesis and detailed routing. It is driving toward a
place-and-route flow whose placement density, RUDY congestion, wirelength,
timing slack and DRC violations are inspectable and steerable as bounded,
deterministic JSON at every stage, verified end to end by `klayout-tools`
DRC/LVS and `chronos` STA on open PDKs (`sky130`, `gf180mcu`, `ihp-sg13g2`,
`asap7`). Every module is written from published specifications and papers and
checked against external black-box oracles, sharing none of their source
([`README.md`](README.md), [`CONTRIBUTING.md`](CONTRIBUTING.md)).

Status as of 2026-12-21, `main` @ `c0af96d`. This file orders the work. It is
not the evidence of record: that is the five-step plan in
[`README.md` §The plan](README.md#the-plan), the rules in
[`CLAUDE.md`](CLAUDE.md) and [`CONTRIBUTING.md`](CONTRIBUTING.md), the tests
under [`ariadne-pnr/tests/`](ariadne-pnr/tests/), and the issues linked below.
`WORK_PLAN.md` is a generated snapshot of the tracker, not direction.

## Where it stands

The plan has five steps. Step 1 is done, step 2 is half done, and steps 3 to 5
have no code.

**Done and tested on `main`:**

- **Step 1, licence gate and LEF 5.8 / DEF 5.8 front end** (#1, closed). CI
  gates dependency licences and spec-route isolation
  ([`ci.yml`](.github/workflows/ci.yml),
  [`scripts/licence-gate.sh`](scripts/licence-gate.sh), #4). The crate reads
  and writes a LEF 5.8 subset (units, sites, layers, vias, generated via
  rules, macro abstracts with pins and obstructions) and a DEF 5.8 subset
  (header, die area, rows, tracks, components, pins, via definitions,
  connectivity, routed wiring) in exact database units, and validates a DEF
  design against its LEF library (#5 to #10).
- **Step 2, metrics half** (#39, closed by #40; #48). The `metrics` module
  and the `ariadne-metrics` command report HPWL, rectilinear Steiner
  wirelength estimates, bin density, displacement and directional RUDY
  congestion as bounded, deterministic JSON. The Steiner estimate is exact up
  to 9 distinct pin positions, a heuristic up to 64 and a minimum spanning
  tree beyond; it is written from the published algorithms and uses no FLUTE
  lookup table.
- **One external import reference.** OpenROAD reads the SKY130-like fixture
  set end to end; the check runs in `cargo test` when an `openroad` binary is
  on `PATH` and is skipped otherwise
  ([`ariadne-pnr/README.md`](ariadne-pnr/README.md), #34).

- **An SG13G2-like fixture set.** `tests/fixtures/ihp_sg13g2_like` declares the
  seven routing layers and goes through placement, clock-tree buffering,
  filler insertion and routing; OpenROAD `26Q3-1510-g6cb3f2b704` imports the
  committed and the routed DEF with no warning or error
  ([`ariadne-pnr/README.md`](ariadne-pnr/README.md), #281). The flow is clean
  on the set's spacing deck at placement seed 3, not at the default seed
  (#285).

**Not done:**

- No legalizer, placer, clock-tree synthesizer or router exists:
  [`ariadne-pnr/src/lib.rs`](ariadne-pnr/src/lib.rs) exposes only `def`,
  `diagnostic`, `geometry`, `lef` and `metrics`.
- The GF180-like and ASAP7-like fixture sets are not import references yet:
  OpenROAD stops in their `PINS` section on DEF pin polygons
  ([`ariadne-pnr/README.md`](ariadne-pnr/README.md)).
- [`docs/specs/`](docs/specs/README.md) holds no specification, and the
  `docs/sources.md` that [`CONTRIBUTING.md`](CONTRIBUTING.md) names does not
  exist. Nothing has needed the spec route so far.
- No timing input exists: nothing reads Liberty, and no interchange with
  `chronos` or `pex` is defined.
- The crate version is `0.1.0` ([`Cargo.toml`](Cargo.toml)); it is not yet
  published on crates.io (#233).

## Now

- **#38, Abacus row/site legalization and an independent placement verifier**
  (`loom:very-important`). This is the remaining half of step 2 and the
  handoff that the placer in #3 needs. It is the only dispatchable issue. Four
  builder attempts on 2026-12-20 ended without a pull request (recorded on
  #38), so the issue may need to be split or re-scoped before it lands.
- **#2, the step 2 parent** (`loom:important`, held). Its metrics half landed
  as #39 and its legalizer half is #38; it closes when #38 does.

## Next

- **#3, analytical global placer** (step 3): smooth wirelength (weighted
  average or log-sum-exp), electrostatic density on a power-of-two grid with a
  self-contained radix-2 DCT/FFT solver, and a Nesterov loop with per-iteration
  JSON telemetry. Held on #2. The curator notes on #3 propose splitting it into
  `wirelength`, `density` and `global` issues once #2 lands, and observe that
  the first two need only plain coordinate arrays, so they could start before
  the legalizer does.

## Later

Named in [`README.md` §The plan](README.md#the-plan), with no issue filed yet:

- **Step 4, clock-tree synthesis and gate buffering.** Zero- or bounded-skew
  topology construction (DME or clustering), buffer insertion against Liberty
  slew and capacitance limits, incremental legalization.
- **Step 5, global and detailed routing.** A negotiated-congestion global
  router and a track-assigned A* detailed router on a multi-layer track and via
  grid, with DRC-aware pin access, verified end to end by `klayout-tools`
  DRC/LVS and `chronos` STA on the four open PDKs.
- **Timing-driven placement.** Step 3 is titled timing- and wirelength-driven;
  #3 covers the wirelength and density terms only.

## Blocked and waiting

- **#3** waits on #2, which waits on #38.
- **#2** was returned by review for a split, which produced #38 and #39. It
  stays held until #38 closes.

## Not planned

- **Copying or translating another EDA tool.** No code, comments, grammars,
  lookup tables, error messages or test fixtures come from another tool.
  Copyleft sources are run as black boxes, or read only through the spec route
  ([`CONTRIBUTING.md`](CONTRIBUTING.md)).
- **Copyleft dependencies.** CI admits only the permissive licences listed in
  [`deny.toml`](deny.toml); #3 rules out FFTW by name and requires a
  self-contained solver.
- **Sharing oracle source.** OpenROAD, `klayout-tools`, `chronos` and OpenSTA
  are external verification oracles only ([`README.md`](README.md)).
- **Unmeasured performance claims.** A speed or accuracy claim cites its
  benchmark, hardware, reference version and reproducing command
  ([`CLAUDE.md`](CLAUDE.md)).
- **Unbounded or non-deterministic report output.** Every query and report
  surface emits a deterministic JSON schema with explicit pagination or
  truncation bounds ([`CLAUDE.md`](CLAUDE.md)).
- **Ad-hoc duplicate interchange schemas.** Shared formats are coordinated
  with `klayout-tools`, `chronos`, `pex` and `pdks` ([`CLAUDE.md`](CLAUDE.md)).
- **Movable multi-height cells in the first legalizer.** #38 supports
  single-row-height movable cells and reports the rest as explicit
  diagnostics. Whether they come later is not stated.

## Open direction questions

1. Answered on 2026-12-22 (#48): the Steiner wirelength estimates named in step 2 of the plan are part of step 2 and due before the placer (#3). The metrics module now reports them.
2. Steps 4 and 5 (clock-tree synthesis, global and detailed routing) have no issues. Should they be filed and scoped now, or only after the placer in #3 lands?
3. Step 3 is titled timing-driven and step 4 buffers against Liberty limits, but the repository has no timing input. Does this crate get its own Liberty reader, or does it take timing data from `chronos` through a shared interchange format, and which step introduces it?
4. The end-to-end target names four open PDKs, while the fixtures cover SKY130-like, SG13G2-like, GF180-like and ASAP7-like sets and only the first two are OpenROAD import references. Which PDK is the first end-to-end target, and should the other fixture sets be made import references before placement work depends on them?
5. #38 has ended four builder attempts without a pull request. Should it be split (for example the verifier first, then the legalizer), as #1, #2 and #3 were or are proposed to be, or kept as one issue?
