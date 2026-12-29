//! GW-U-341: a check that couldn't be asked is no problem of its own, and the engine that didn't answer is.
use super::{Asked, checks};
use serde_json::json;
use tqa_sandbox::SandboxError;

// TEST: GW-U-341
#[test]
fn gw_u_341_an_engine_that_is_away_is_the_one_problem() {
    let away = SandboxError::Backend("refused".into());
    assert_eq!(
        checks(false, Asked::of(Err(&away)), Asked::of(Err(&away))),
        json!({
            "backend_preflight": false, "image_present": false, "runtime_revision": false,
            "image_present_asked": false, "runtime_revision_asked": false,
        })
    );
}

// TEST: GW-U-341
#[test]
fn gw_u_341_a_missing_image_has_no_version_to_be_too_old() {
    assert_eq!(
        checks(
            true,
            Asked::of(Ok(false)),
            Asked::of(Err(&SandboxError::ImageNotFound))
        ),
        json!({
            "backend_preflight": true, "image_present": false, "runtime_revision": false,
            "runtime_revision_asked": false,
        })
    );
}

// TEST: GW-U-341
#[test]
fn gw_u_341_an_old_image_is_the_one_problem_and_a_good_one_is_none() {
    let old = SandboxError::RuntimeTooOld { needs: 18, has: 1 };
    assert_eq!(
        checks(true, Asked::Passed, Asked::of(Err(&old))),
        json!({"backend_preflight": true, "image_present": true, "runtime_revision": false})
    );
    assert_eq!(
        checks(true, Asked::Passed, Asked::Passed),
        json!({"backend_preflight": true, "image_present": true, "runtime_revision": true})
    );
}

// TEST: GW-U-341
#[test]
fn gw_u_341_an_engine_that_stops_answering_between_two_checks_is_named() {
    for (image, revision) in [
        (Asked::of(Err(&SandboxError::Timeout)), Asked::Passed),
        (Asked::Passed, Asked::of(Err(&SandboxError::Timeout))),
    ] {
        assert_eq!(checks(true, image, revision)["backend_preflight"], false);
    }
}
