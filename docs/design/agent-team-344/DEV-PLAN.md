# Issue #344: helper waits and workspace labels

[Issue](https://github.com/TensorQuay/tensorquay-agent/issues/344) · [Scope and tests](https://github.com/TensorQuay/tensorquay-agent/issues/344#issuecomment-8112948519) · [Workspace addition](https://github.com/TensorQuay/tensorquay-agent/issues/344#issuecomment-8113059385) · [Test cases](TEST-CASES.md)

## Reproduction and diagnosis

With four slots, two Desktop sessions and both sessions occupied, two independent helpers that inherit the
lead's Desktop must wait even when slots are available. The task stream already knows `desktop_sessions`.
The team read keeps a slot position but loses the reason. The panel guesses from the workspace and the lead
hears that a slot will free. A copy isolates files; it does not change which environment a helper needs.

The lead's calls alone can reach the shared cutoff. A queued helper has no model usage. This explains the
reported symptoms without assuming that Desktop occupancy in the original installation has been verified.

## Part A first: report the actual wait and workspace

| Step | Change | Check |
|---|---|---|
| A1 | Run the original tests on a clean `main`, then apply only the new tests locally. Record the base SHA and the defect each failure demonstrates. Do not submit a tests-only PR. | GW-I-670–673, GW-U-340, TOOL-U-190, WEB-U-840 and WEB-U-841. Separate regression failures from compatibility checks that already pass. |
| A2 | In the team read and helper transcript, keep the validated admission reason, not just `slot_place`. Use the same observation for reason and position. Keep current authorization and charging. | GW-U-340, GW-I-670–673. Compare with the helper's stream. |
| A3 | Have the lead's `read_helper` and, when evidence is available, `start_member` name the wait. Do not predict a slot for a Desktop wait. | TOOL-U-190. Preserve watcher advice, tool availability and untrusted transcript boundaries. |
| A4 | Use the reason in the strip, sidebar and All helpers. Show a separate workspace label on the helper page and in All helpers, without repeating the workspace title. | WEB-U-840/841, WEB-U-239 and WEB-U-393. Reuse existing words and translate new ones in every catalogue. |
| A5 | Update ADR-0034 S6, the UI and user guides, API schema, generated clients and changelog with the fix. Run the gates and submit A before B. | No changes to admission order, Desktop limits or stopping thresholds. |

### Response examples for review

- Proposed optional field: `reason` beside `position` for a queued helper, also on the runtime's `now` and on
  `member` if known at start. Reuse the task queue's values. An omitted or unknown reason keeps today's team
  wording and never becomes arbitrary text in a tool result. A helper no longer queued must lose the wait label.
- `position` remains one-based and retains its existing meaning (GW-U-199). A Desktop queue's `ahead` must not
  be presented as a slot position. Check Desktop progress through the existing task stream in GW-I-671.
- The team already supplies `helpers[].workspace`. For the helper page, propose an optional `workspace` on the
  member's conversation team summary. Explicit `own_copy` means “Own copy”; `my_files` means “On the lead's files”.
  A missing mode supplies no label. Never infer a mode from a name, task title, budget or queue reason.

## Part B after A: give a useful answer at creation

1. Keep creation successful at capacity. Describe occupied and allowed Desktops and whether the lead holds one.
   Name only authorized profiles whose environment does not require a Desktop. Do not select one for the lead.
2. Display the stored assignment read-only while queued. Use the helper's existing access checks. Show one card
   per assignment across reconnect, first execution and later rounds, without giving it a cancel action.
   Preserve the untrusted-content boundary. Extend TOOL-U-190 and WEB-U-840; see [test cases](TEST-CASES.md).
3. Keep changes to `manager/admission.rs` and `ConversationControls.tsx` small. Refresh from upstream after the
   next fix release. Coordinate before changing `teams/first_turn.rs` or `teams/wake.rs`; neither is needed for A1.

## Boundaries and delivery

Keep the 10% lead reserve and existing 1–99% administrator setting. Larger or live budgets and usage reporting
belong in one separate discussion. Delegation wording belongs in another with an invented example. No new budget
policy, automatic fallback, polling loop or permission change is proposed here.

Use [CONTRIBUTING](../../../CONTRIBUTING.md) and the [pre-submission checks](TEST-CASES.md#pre-submission-checks).
Regenerate `openapi.json` and web outputs with any API changes. Keep the failing baseline as evidence, not as a
submission. **Before any PR, including a draft, pass the unit and regression suites, gateway API tests against
PostgreSQL, browser checks at both widths and contributor checks.** Repeat on the final revision after refreshing
from upstream. Missing prerequisites or failures in those checks block submission.

Request [Docker stack verification](TEST-CASES.md#maintainer-stack-verification) from the maintainers before
merge. Report that handoff separately; it is not a local pass. Review A and B independently; a rollback of B
must leave A usable on its own.
