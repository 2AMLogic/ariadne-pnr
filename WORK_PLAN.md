# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.
Direction lives in the hand-written roadmap: [`ROADMAP.md`](ROADMAP.md).

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-24T06:50:00Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

- **#67**: feat: add Abacus row legalization and an independent placement verifier *(held: champion critical-file hold)*
- **#94**: fix(check): honour DEF bus bit characters and set supplies aside *(held: champion merge-risk hold)*

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

- **#38**: Implement Abacus row/site standard-cell legalization and independent placement verifier

## Important

`loom:important`; taken before unlabelled work.

- **#2**: Implement row/site Abacus standard-cell legalizer and deterministic JSON physical metrics (HPWL, density, RUDY congestion) *(held)*

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

_None._

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#38**: Implement Abacus row/site standard-cell legalization and independent placement verifier
- **#77**: Score the 14 published Agentic-EDA layouts with open tools
- **#81**: Checker: placement, routing, power and DRC gates on a finished DEF
- **#86**: Checker: a DEF bus-bit or power-net convention turns a correct submission into a fail
- **#116**: scorer reads 0 mm of wire from asap7-black_parrot: routed points with a third value are skipped
- **#117**: score.py runs ariadne-check without openroad on PATH, so placement_legal is always unverified
- **#122**: DEF reader refuses GCELLGRID, so ariadne-check cannot read the flow's own bp_fe DEF

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

_None._

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides).

- **#67**: feat: add Abacus row legalization and an independent placement verifier — closes #38 *(held: champion critical-file hold)*
- **#94**: fix(check): honour DEF bus bit characters and set supplies aside — closes #86 *(held: champion merge-risk hold)*
- **#125**: fix: source env.sh before ariadne-check in the layout scorer — closes #117

## Proposed

Issues carrying `loom:curated`.

- **#38**: Implement Abacus row/site standard-cell legalization and independent placement verifier *(curated)*
- **#77**: Score the 14 published Agentic-EDA layouts with open tools *(curated)*
- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker *(curated)* *(held)*
- **#81**: Checker: placement, routing, power and DRC gates on a finished DEF *(curated)*
- **#83**: Checker: pinned designs, OpenROAD baselines, seeded faults and coverage limits *(curated)* *(held)*
- **#86**: Checker: a DEF bus-bit or power-net convention turns a correct submission into a fail *(curated)*
- **#97**: LEF reader refuses VERSION 5.6, so ariadne-check cannot read the Nangate45 cell LEF *(curated)* *(held)*
- **#116**: scorer reads 0 mm of wire from asap7-black_parrot: routed points with a third value are skipped *(curated)*
- **#117**: score.py runs ariadne-check without openroad on PATH, so placement_legal is always unverified *(curated)*
- **#120**: Check the library SPACING block and the MACRO statement order against the published LEF/DEF reference *(curated)* *(held)*
- **#122**: DEF reader refuses GCELLGRID, so ariadne-check cannot read the flow's own bp_fe DEF *(curated)*

## Proposed (Architect / Hermit)

- **#74**: Nest DEF Row step inside its DO repetition: the type allows partial STEP records that every reader must refuse *(hermit)* *(held)*
- **#76**: Remove the Omissions kind cap and unlisted(): the statement table already bounds the record, so the overflow cannot happen *(hermit)* *(held)*

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 2 |
| Very important | 1 |
| Important | 1 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 0 |
| In Progress (`loom:building`) | 7 |
| Held, no other bucket | 4 |
| PRs awaiting review | 0 |
| Approved PRs awaiting merge | 3 |
| Curated | 11 |
| Architect / Hermit proposals | 2 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
