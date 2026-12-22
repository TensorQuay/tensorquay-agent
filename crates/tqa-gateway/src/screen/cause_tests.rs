//! GW-U-268: every teardown reason maps to one hand-back cause (ADR-0039 section 6, amended 19 Dec 2026). A Take over
//! its sandbox's end cut short is told by that end: the person's access changed, or the sandbox ended, with why. Never a
//! page that closed. A deleted task records nothing: its notices go with it.
use super::{Cause, cause};
use crate::manager::Teardown;
use tqa_types::ScreenEndedWhy;

/// Every teardown reason with the cause it gives. The match below fails to compile when a reason has no arm, so a new
/// reason can't come without its row here.
fn rows() -> Vec<(Teardown, Option<Cause>)> {
    let other = Some(Cause::SandboxEnded(ScreenEndedWhy::Other));
    let lost = Some(Cause::SandboxEnded(ScreenEndedWhy::Lost));
    let changed = Some(Cause::SandboxEnded(ScreenEndedWhy::EnvironmentChanged));
    let rows = vec![
        (Teardown::WorkspaceAccess, Some(Cause::AccessChanged)),
        (Teardown::PersonOff, Some(Cause::AccessChanged)),
        (Teardown::Lost, lost),
        (Teardown::RepeatedLoss, lost),
        (Teardown::Refused, lost),
        (Teardown::Reconcile, lost),
        (Teardown::Unconfirmed, lost),
        (Teardown::EnvironmentSwitch, changed),
        (Teardown::RuntimeUpdate, changed),
        (Teardown::HandOver, other),
        (Teardown::Eviction, other),
        (Teardown::Administrator, other),
        (Teardown::WorkspaceDeleted, other),
        (Teardown::TeamStopped, other),
        (Teardown::Idle, other),
        (Teardown::Lifetime, other),
        (Teardown::LifetimeBusy, other),
        (Teardown::Quota, other),
        (Teardown::StartFailed, lost),
        (Teardown::Retry, other),
        (Teardown::Stray, other),
        (Teardown::TaskDeleted, None),
    ];
    for (reason, _) in &rows {
        match reason {
            Teardown::HandOver
            | Teardown::Eviction
            | Teardown::Administrator
            | Teardown::EnvironmentSwitch
            | Teardown::WorkspaceDeleted
            | Teardown::TeamStopped
            | Teardown::Idle
            | Teardown::Lifetime
            | Teardown::LifetimeBusy
            | Teardown::Unconfirmed
            | Teardown::Refused
            | Teardown::Quota
            | Teardown::StartFailed
            | Teardown::TaskDeleted
            | Teardown::RepeatedLoss
            | Teardown::Retry
            | Teardown::Reconcile
            | Teardown::Lost
            | Teardown::Stray
            | Teardown::RuntimeUpdate
            | Teardown::WorkspaceAccess
            | Teardown::PersonOff => {}
        }
    }
    rows
}

// TEST: GW-U-268
#[test]
fn gw_u_268_every_teardown_reason_gives_one_cause() {
    let rows = rows();
    assert_eq!(rows.len(), 22, "one row per reason");
    for (reason, expected) in rows {
        assert_eq!(cause(reason), expected, "{}", reason.as_str());
    }
}
