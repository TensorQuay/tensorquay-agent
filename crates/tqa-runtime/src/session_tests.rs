//! RT-I-086 (and RT-I-085's session half): a later registration of the same session, after a redial, takes every field
//! that isn't frozen; the next run is given the session as it then stands (`start` clones it).
use super::Session;
use serde_json::{Value, json};
use tqa_types::ClientFrame;

const CA_ONE: &str = "-----BEGIN CERTIFICATE-----\nQ0FPTkU=\n-----END CERTIFICATE-----\n";
const CA_TWO: &str = "-----BEGIN CERTIFICATE-----\nQ0FUV08=\n-----END CERTIFICATE-----\n";

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A session.config, with `changes` over the fixture's fields.
fn parsed(changes: &Value) -> Result<Session, Box<dyn std::error::Error>> {
    let mut value = json!({"type":"session.config","conversation_id":"conversation","last_stored_seq":0,
        "route":{"name":"local","protocol":"openai_chat","model":"fake-model","relay_path":"/relay/r/local",
            "context_window":32768,"max_output":4096,"native_tools":true,"parallel_tools":true,"vision":false,
            "reasoning":null},
        "network":{"allowed":[],"more":0},"limits":{"max_steps":10,"wall_clock_secs":600,"tool_result_bytes":8192},
        "workspace":{"display":"/workspace"},"protocol":1,"watchers":true});
    for (name, field) in changes.as_object().ok_or("an object")? {
        value[name] = field.clone();
    }
    Ok(Session::parse(ClientFrame::parse(&serde_json::to_vec(&value)?)?)?.0)
}

/// Registered with `before`, registered again with `after`: the session as the next run gets it.
fn again(before: &Value, after: &Value) -> Result<(Session, Session), Box<dyn std::error::Error>> {
    let mut current = parsed(before)?;
    let next = parsed(after)?;
    current.compare_frozen(&next)?;
    current.registered_again(next.clone());
    Ok((current, next))
}

// TEST: RT-I-086
#[test]
fn rt_i_086_a_later_registration_takes_the_new_host_ca() -> TestResult {
    let (current, next) = again(&json!({"host_ca": CA_ONE}), &json!({"host_ca": CA_TWO}))?;
    assert_eq!(current.host_ca.as_deref(), Some(CA_TWO));
    assert_eq!(current.host_ca, next.host_ca);
    Ok(())
}

// TEST: RT-I-086
#[test]
fn rt_i_086_a_later_registration_takes_the_new_computer_limits() -> TestResult {
    let (current, _) = again(
        &json!({"computer_limits": {"max_screenshots_per_run": 50, "max_actions_per_run": 300}}),
        &json!({"computer_limits": {"max_screenshots_per_run": 5, "max_actions_per_run": 7}}),
    )?;
    assert_eq!(current.computer_limits.max_screenshots_per_run, 5);
    assert_eq!(current.computer_limits.max_actions_per_run, 7);
    Ok(())
}

// TEST: RT-I-086
#[test]
fn rt_i_086_a_later_registration_takes_the_new_gateway_revision() -> TestResult {
    let (current, _) = again(
        &json!({"gateway_revision": 16}),
        &json!({"gateway_revision": 17}),
    )?;
    assert_eq!(current.gateway_revision, Some(17));
    Ok(())
}

// TEST: RT-I-085
#[test]
fn rt_i_085_a_later_registration_takes_the_new_keep_sign_in() -> TestResult {
    for (before, after) in [(true, false), (false, true)] {
        let (current, _) = again(
            &json!({"keep_sign_in": before}),
            &json!({"keep_sign_in": after}),
        )?;
        assert_eq!(current.keep_sign_in, after, "{before} then {after}");
    }
    Ok(())
}

/// A route of the fixture's shape named `name`.
fn route(name: &str) -> Value {
    json!({"name": name, "protocol": "openai_chat", "model": format!("{name}-model"),
        "relay_path": format!("/relay/r/{name}"), "context_window": 32768, "max_output": 4096,
        "native_tools": true, "parallel_tools": true, "vision": false, "reasoning": null})
}

// TEST: RT-I-086
/// The fallback routes move with the route: a new route with the old fallbacks would be worse than both old.
#[test]
fn rt_i_086_a_later_registration_takes_the_new_fallback_routes_with_the_route() -> TestResult {
    let (current, _) = again(
        &json!({"fallback_routes": [route("old-fallback")]}),
        &json!({"route": route("second"), "fallback_routes": [route("new-fallback")]}),
    )?;
    assert_eq!(current.route.name, "second");
    let names: Vec<&str> = current
        .fallback_routes
        .iter()
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(names, ["new-fallback"]);
    Ok(())
}

// TEST: RT-I-086
/// The control: what a later registration took before, the route and the watchers' switch, it still takes.
#[test]
fn rt_i_086_a_later_registration_still_takes_the_route_and_the_watchers() -> TestResult {
    let (current, _) = again(
        &json!({}),
        &json!({"watchers": false, "route": {"name":"second","protocol":"openai_chat","model":"second-model",
            "relay_path":"/relay/r/second","context_window":32768,"max_output":4096,"native_tools":true,
            "parallel_tools":true,"vision":false,"reasoning":null}}),
    )?;
    assert_eq!(current.route.name, "second");
    assert!(!current.watchers);
    Ok(())
}

// TEST: RT-I-086
/// All of them at once: after a later registration the session is the new one, field for field, since the frozen
/// fields were equal.
#[test]
fn rt_i_086_after_a_later_registration_the_session_is_the_new_one() -> TestResult {
    let (current, next) = again(
        &json!({"host_ca": CA_ONE, "keep_sign_in": true, "gateway_revision": 16,
            "fallback_routes": [route("old-fallback")],
            "computer_limits": {"max_screenshots_per_run": 50, "max_actions_per_run": 300}}),
        &json!({"host_ca": CA_TWO, "keep_sign_in": false, "gateway_revision": 17,
            "fallback_routes": [route("new-fallback")],
            "computer_limits": {"max_screenshots_per_run": 5, "max_actions_per_run": 7}}),
    )?;
    assert_eq!(current, next);
    Ok(())
}
