# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.
Direction lives in the hand-written roadmap: [`ROADMAP.md`](ROADMAP.md).

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-25T08:45:45Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

- **#3**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks

## Important

`loom:important`; taken before unlabelled work.

- **#83**: Checker: pinned designs, OpenROAD baselines, seeded faults and coverage limits

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

- **#3**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks
- **#151**: Checker: verify from the DEF geometry that each net's wiring joins its pins, supplies included

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#74**: Nest DEF Row step inside its DO repetition: the type allows partial STEP records that every reader must refuse
- **#76**: Remove the Omissions kind cap and unlisted(): the statement table already bounds the record, so the overflow cannot happen
- **#83**: Checker: pinned designs, OpenROAD baselines, seeded faults and coverage limits
- **#152**: Read DEF BLOCKAGES, REGIONS, GROUPS and component options instead of refusing the file

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

- **#159**: refactor(def): nest ROW STEP inside its DO repetition

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides).

_None._

## Proposed

Issues carrying `loom:curated`.

- **#3**: Add the Nesterov analytical global placer loop, legalization handoff and placement benchmarks *(curated)*
- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker *(curated)* *(held)*
- **#83**: Checker: pinned designs, OpenROAD baselines, seeded faults and coverage limits *(curated)*
- **#97**: LEF reader refuses VERSION 5.6, so ariadne-check cannot read the Nangate45 cell LEF *(curated)* *(held)*
- **#116**: scorer reads 0 mm of wire from asap7-black_parrot: routed points with a third value are skipped *(curated)* *(held)*
- **#120**: Check the library SPACING block and the MACRO statement order against the published LEF/DEF reference *(curated)* *(held)*
- **#127**: layout_stats.py counts a + USE SIGNAL-only net as routed and a net's closing ; as a via *(curated)* *(held)*
- **#151**: Checker: verify from the DEF geometry that each net's wiring joins its pins, supplies included *(curated)*
- **#152**: Read DEF BLOCKAGES, REGIONS, GROUPS and component options instead of refusing the file *(curated)*

## Proposed (Architect / Hermit)

_None._

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 1 |
| Important | 1 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 2 |
| In Progress (`loom:building`) | 4 |
| Held, no other bucket | 3 |
| PRs awaiting review | 1 |
| Approved PRs awaiting merge | 0 |
| Curated | 9 |
| Architect / Hermit proposals | 0 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
