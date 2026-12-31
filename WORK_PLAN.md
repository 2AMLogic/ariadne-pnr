# Work Plan

Backlog snapshot from current GitHub label state, maintained by the Guide role.
Direction lives in the hand-written roadmap: [`ROADMAP.md`](ROADMAP.md).

The body below is a snapshot of GitHub label state as of the last merged docs-maintenance PR — it may lag live labels until the next one merges. The `_Generated:` stamp at the top of the generated region dates the snapshot; `git log -1 -- WORK_PLAN.md` finds the merge that wrote it.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

<!-- guide:plan-body:start -->
_Generated: 2026-12-31T01:29:24Z (snapshot; compare against live labels)_
## Operator Attention: Merge-Risk-Hold Pileup

Judge-approved PRs under a hold (`loom:blocked` or `loom:operator`) — a human merge decision, or the prerequisite shown, is missing.

_None._

## Very Important

`loom:very-important` (one counts per workspace); every stage takes these first.

_None._

## Important

`loom:important`; taken before unlabelled work.

_None._

## Ready

Human-approved issues (`loom:issue`) ready for implementation — excluding held (`loom:blocked`/`loom:operator`/`loom:frozen`), `loom:building`, and issues with an open linked PR (native admission `OPEN_PR`; listed under Issues with Open PRs).

- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker

## Issues with Open PRs (Not Dispatchable)

`loom:issue` issues an open linked PR already holds — native admission would refuse them (`OPEN_PR`); listed with the PR and its stage, not counted above.

_None._

## In Progress

Issues currently being built (`loom:building`).

- **#350**: Run the whole engine chain, power grid and fill included, through ariadne-route on the SKY130 counter and get an ariadne-check pass (PR #353)

## PRs Awaiting Review

PRs waiting on Judge (`loom:review-requested`).

- **#353**: feat: route and verify the powered SKY130 counter

## Approved (Awaiting Merge)

PRs that passed review (`loom:pr`); unmarked PRs are queued for Champion auto-merge, PRs marked `*(held …)*` are not (the hold decides), and PRs marked `*(draft: not queued)*` are drafts the Champion queue skips.

_None._

## Proposed

Issues carrying `loom:curated`.

- **#79**: Trial: one agent builds an end-to-end place-and-route flow against the independent checker *(curated)*
- **#350**: Run the whole engine chain, power grid and fill included, through ariadne-route on the SKY130 counter and get an ariadne-check pass *(curated)*

## Proposed (Architect / Hermit)

- **#313**: Write the shared legalization object once for CTS and repair *(hermit)*
- **#327**: Consolidate generated DEF via rectangle arithmetic *(hermit)*
- **#336**: Share the duplicate-field guard between LEF and DEF readers *(hermit)*
- **#338**: Share disjoint-set bookkeeping for metal connectivity *(hermit)*
- **#341**: Share the DEF object builders between the CTS and repair test fixtures *(hermit)*
- **#344**: Reuse rectangle overlap for PARTIAL placement occupancy *(hermit)*
- **#347**: Inline the single-use Json::at_opt lookup in the flow tests *(hermit)*
- **#354**: Retire the place_route example now that ariadne-place and ariadne-route do its job *(hermit)*

## Epics

_None._

## Backlog Balance

| Bucket | Count |
|------|-------|
| Operator merge-risk holds | 0 |
| Very important | 0 |
| Important | 0 |
| Ready (`loom:issue`, net of holds/building/open-linked-PRs) | 1 |
| In Progress (`loom:building`) | 1 |
| Held, no other bucket | 1 |
| PRs awaiting review | 1 |
| Approved PRs awaiting merge | 0 |
| Curated | 2 |
| Architect / Hermit proposals | 8 |
| Active epics | 0 |
<!-- guide:plan-body:end -->
