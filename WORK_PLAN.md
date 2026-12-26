# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.
Direction lives in the hand-written roadmap: [`ROADMAP.md`](ROADMAP.md).

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-26T17:57:10Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

_None._

## Important

`loom:important`; taken before unlabelled work.

- **#189**: Add a soft-block and macro+fence rectilinear floorplan packer (sequence-pair + Stockmeyer shape curves)
- **#191**: Honor DEF BLOCKAGES (PLACEMENT and ROUTING) and component + HALO in place, legalize, and route *(held)*
- **#192**: Add track assignment and DRC-aware A* detailed router writing DEF 5.8 + ROUTED wiring *(held)*
- **#193**: Add timing-driven placement net weighting and gate buffering/sizing from chronos timing JSON *(held)*
- **#196**: Emit and independently verify routed DEF from physical GCell guides *(held)*
- **#198**: Enforce DEF partial placement blockage density limits
- **#215**: Repair placement electrical violations with sizing and repeaters *(held)*

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

_None._

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#195**: Derive detailed tracks, pin access and obstacle checks from placed LEF/DEF
- **#214**: Weight global placement by Chronos net criticality

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

- **#205**: Derive detailed tracks, pin access and obstacle checks from placed LEF/DEF

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides).

- **#185**: trials: protocol, harness and pilot of the agent place-and-route trial

## Proposed

Issues carrying `loom:curated`.

- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker *(curated)* *(held)*
- **#195**: Derive detailed tracks, pin access and obstacle checks from placed LEF/DEF *(curated)*
- **#196**: Emit and independently verify routed DEF from physical GCell guides *(curated)* *(held)*
- **#198**: Enforce DEF partial placement blockage density limits *(curated)*
- **#214**: Weight global placement by Chronos net criticality *(curated)*

## Proposed (Architect / Hermit)

_None._

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 0 |
| Important | 7 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 0 |
| In Progress (`loom:building`) | 2 |
| Held, no other bucket | 2 |
| PRs awaiting review | 1 |
| Approved PRs awaiting merge | 1 |
| Curated | 5 |
| Architect / Hermit proposals | 0 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
