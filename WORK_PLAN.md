# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.
Direction lives in the hand-written roadmap: [`ROADMAP.md`](ROADMAP.md).

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-25T14:16:29Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

- **#3**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks

## Important

`loom:important`; taken before unlabelled work.

_None._

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

- **#3**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks
- **#151**: Checker: verify from the DEF geometry that each net's wiring joins its pins, supplies included

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#174**: Checker baselines: timing and power metrics are unverified on both designs, and stack.wells is not yet used

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

_None._

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides).

_None._

## Proposed

Issues carrying `loom:curated`.

- **#3**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks *(curated)*
- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker *(curated)*
- **#97**: LEF reader refuses VERSION 5.6, so ariadne-check cannot read the Nangate45 cell LEF *(curated)* *(held)*
- **#116**: scorer reads 0 mm of wire from asap7-black_parrot: routed points with a third value are skipped *(curated)* *(held)*
- **#120**: Check the library SPACING block and the MACRO statement order against the published LEF/DEF reference *(curated)* *(held)*
- **#127**: layout_stats.py counts a + USE SIGNAL-only net as routed and a net's closing ; as a via *(curated)* *(held)*
- **#151**: Checker: verify from the DEF geometry that each net's wiring joins its pins, supplies included *(curated)*
- **#174**: Checker baselines: timing and power metrics are unverified on both designs, and stack.wells is not yet used *(curated)*

## Proposed (Architect / Hermit)

_None._

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 1 |
| Important | 0 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 2 |
| In Progress (`loom:building`) | 1 |
| Held, no other bucket | 3 |
| PRs awaiting review | 0 |
| Approved PRs awaiting merge | 0 |
| Curated | 8 |
| Architect / Hermit proposals | 0 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
