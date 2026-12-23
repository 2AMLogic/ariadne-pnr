# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.
Direction lives in the hand-written roadmap: [`ROADMAP.md`](ROADMAP.md).

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-23T22:49:43Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

- **#67**: feat: add Abacus row legalization and an independent placement verifier *(held: champion critical-file hold)*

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
- **#82**: Checker: timing, power, area, wirelength and electrical metrics

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

_None._

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides).

- **#67**: feat: add Abacus row legalization and an independent placement verifier — closes #38 *(held: champion critical-file hold)*
- **#90**: feat: add placement, routing, power and DRC gates to the checker
- **#91**: feat(check): fill the checker's nine metrics from DEF, LEF and klt sta — closes #82

## Proposed

Issues carrying `loom:curated`.

- **#38**: Implement Abacus row/site standard-cell legalization and independent placement verifier *(curated)*
- **#77**: Score the 14 published Agentic-EDA layouts with open tools *(curated)*
- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker *(curated)* *(held)*
- **#81**: Checker: placement, routing, power and DRC gates on a finished DEF *(curated)*
- **#82**: Checker: timing, power, area, wirelength and electrical metrics *(curated)*
- **#83**: Checker: pinned designs, OpenROAD baselines, seeded faults and coverage limits *(curated)* *(held)*
- **#86**: Checker: a DEF bus-bit or power-net convention turns a correct submission into a fail *(curated)*

## Proposed (Architect / Hermit)

- **#74**: Nest DEF Row step inside its DO repetition: the type allows partial STEP records that every reader must refuse *(hermit)* *(held)*
- **#76**: Remove the Omissions kind cap and unlisted(): the statement table already bounds the record, so the overflow cannot happen *(hermit)* *(held)*

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 1 |
| Very important | 1 |
| Important | 1 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 0 |
| In Progress (`loom:building`) | 4 |
| Held, no other bucket | 4 |
| PRs awaiting review | 0 |
| Approved PRs awaiting merge | 3 |
| Curated | 7 |
| Architect / Hermit proposals | 2 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
