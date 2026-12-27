# Issue #344: test cases

[Development plan](DEV-PLAN.md) · [Acceptance criteria](https://github.com/TensorQuay/tensorquay-agent/issues/344#issuecomment-8112948519) · [Workspace criteria](https://github.com/TensorQuay/tensorquay-agent/issues/344#issuecomment-8113059385)

These are acceptance criteria, not claims of passing tests. Use the reserved IDs in [TEST-PLAN](../../TEST-PLAN.md).

## Gateway fixture

Enable teams with four slots, four per person, at least two helpers and two Desktop sessions. Keep a Desktop
lead running. Hold the other Desktop with a separate task. Request two helpers with independent copies, no
profile overrides, and distinct roles and idempotency keys. Wait for both first turns to reach admission, not
just for the creation responses. Bound waits by the fixture deadline. Do not infer occupancy from elapsed time.

| ID | Priority | Action | Required result |
|---|---|---|---|
| GW-I-670 | P1 | Run admission with both Desktops occupied. Compare both initial task streams, team read and usage. | Both queued with `desktop_sessions`, no slot position, no environment started and no model usage. |
| GW-I-671 | P1 | Release only the other Desktop through the normal safe release path. Run one admission pass. | Exactly one helper starts. The other remains queued for a Desktop, with one fewer ahead on its task stream. No duplicate first turn. |
| GW-I-672 | P1 | Start with a permitted non-Desktop profile under the same Desktop pressure. | The helper starts using an available slot. No Desktop is evicted. Starting without that profile still waits. |
| GW-I-673 | P0 | Charge only the lead, crossing 90% while both helpers wait. Then free capacity. | Both are handed back once. The lead learns they never ran and why. No late start or helper charge. The lead can still finish. |
| GW-U-340 | P1 | Map the five known reasons, a missing one, an unknown one, zero ahead and the maximum queue value. | Preserve reasons and existing slot numbering. Missing and unknown fields remain compatible. A Desktop wait does not gain a slot position. |
| TOOL-U-190 | P1 | Give `start_member` and `read_helper` queued Desktop replies. Repeat with older answers and a new reason. | Both identify a Desktop wait. Neither promises a slot. Do not echo unknown values or alter transcript trust. Part B adds occupancy, lead ownership and authorized profile suggestions. |
| WEB-U-840 | P1 | Compare each reason in the team panel and helper status. Check 390 and 1280 px. Refresh after admission. | The resource agrees with the task status. No stale wait after starting or horizontal page overflow. In B, the queued brief is readable and replaced exactly once. |
| WEB-U-841 | P1 | Open All helpers and the helper's page for an own copy, the lead's files and a summary without a workspace. | Show the appropriate mode independently of wait reason. Do not guess for an older server. Keep the lead link, shared workspace title and compact header. |

## Part A: compatibility matrix

| Team input | Expected team wording or behavior |
|---|---|
| `desktop_sessions`, either workspace | Waiting for a free desktop, never a slot or a file turn. |
| `slot`, position 1 or 3 | Next or two ahead. Position takes precedence over workspace mode. |
| `workspace`, `my_files` | Waiting for its turn on the lead's files. |
| `own_limit` | Waiting for one of the person's own tasks to finish. |
| `own_sandbox` | Starting, not waiting for a slot. |
| Reason absent or unknown | Keep the existing slot, numbered slot or shared-file fallback. Do not display an unknown string. |
| Working after a queue update | Show Working, even if a stale reason is present. |

## Part B and regression gates

Test the lead holding and not holding a Desktop. Filter inaccessible, disabled and Desktop profiles, including
when no alternative is available. A suggestion cannot mutate the requested profile. Confirm read-only objective,
output, sources and boundaries while queued, no Cancel, no duplicate card at first delivery, no previous-round
brief, and no disclosure to another person. Retain the existing behavior with teams disabled.

## Maintainer stack verification

Request these Docker-dependent checks before merge. Where Docker is unavailable, mark them as pending in the
PR, not passed. This handoff does not include the gateway API, unit or browser tests below.

Use an isolated local installation with invented tasks. Build and pin images from the revision under test as in
[the stack workflow](../../../.github/workflows/web-stack.yml). Also build Desktop and set `TQA_DESKTOP_TEST_IMAGE`
to its image ID. Run both suites without a test filter or `--keep` from the repository root:

```sh
TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite agents
TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite desktop
```

Verify that the web app loads through the gateway, `/readyz` returns 200 and every authenticated readiness
check passes. Exercise PostgreSQL, the scripted model service and actual sandbox runtimes through the browser.
Do not intercept API responses. Record the revision, image IDs, readiness results and each suite's exit status.

The separate suites do not prove that teams behave correctly under Desktop pressure. Also exercise the
[gateway fixture](#gateway-fixture) through the local browser with teams and Desktop enabled together:

1. At 390 and 1280 px, compare the team panel, helper page and lead's `read_helper` result with the actual
   Desktop queue. Check zero helper usage before admission. Verify both workspace labels in separate runs.
2. Release the other Desktop and observe exactly one helper start. Check the remaining wait after reload.
   Repeat with the permitted non-Desktop profile and the lead-only budget cutoff in separate runs.
3. For B, also verify the creation advice and queued brief through first delivery. Keep redacted evidence of
   the transitions and clean up only the test installation. A missing scenario is not a passing result.

## Pre-submission checks

1. Record the upstream revision and original suite results. Run the new regression tests against that revision
   without the fix. Capture the expected versus actual result for each defect. A build error, unavailable service
   or unrelated failure does not demonstrate a regression. Keep compatibility assertions that already pass.
2. Run the same tests with the fix, including all new cases for the part being submitted. Run GW-I-196,
   GW-I-224, GW-I-303, GW-I-304, GW-I-305 and GW-U-199 unchanged. Retain TOOL-U-058/176 and WEB-U-228/239/388/393.
3. From `web/`, run `corepack pnpm run check` and `corepack pnpm run test:e2e` with the locked dependencies
   and browsers from the [web workflow](../../../.github/workflows/web.yml). Verify both 390 and 1280 px.
   Check every locale. Include any changed OpenAPI and generated web files in the same commit.
4. From the repository root, run `./tools/check.sh --member --skip-audit` and the guard audit separately.
   The default Rust suite does not run the ignored database tests. Follow the [gateway workflow](../../../.github/workflows/gateway.yml)
   for SQL metadata verification, PostgreSQL tests and review of tests that pass only on retry.
5. Exercise the real gateway HTTP endpoints and event streams against an isolated PostgreSQL database, using
   the [gateway test setup](../../../crates/tqa-gateway/README.md) with its simulated runtime. PostgreSQL can
   run without Docker. Check GW-I-670–673 by name in the test report; a default run that ignores them does not
   count. Record browser results for both the team panel and helper page separately from API results.
6. Record commands, revisions and results. Re-run after any fix or upstream update. Do not submit a PR or draft
   with a failed or unverified pre-submission check. Do not weaken tests, hide a failure with retries or mark a missing
   prerequisite as a pass. Include before-and-after results in the eventual PR, using only invented examples.
