//! RT-I-106 (18.7.0): a Desktop task's agent is offered to save its screen as a file, on a route without images too;
//! a task without a desktop isn't.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use support::*;
use tqa_types::ClientFrame;

/// The tools the first model request of a run in `frame`'s session offers, as text.
async fn offered(frame: ClientFrame) -> Result<String, Box<dyn std::error::Error>> {
    let browser = tempfile::tempdir()?;
    let f = Fixture::in_memory(vec![answer()]).await?;
    f.gateway.set_session(frame)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(browser.path().join("profile"));
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    let ended = f.wait_event("run.completed").await;
    stop(shutdown, task).await?;
    ended?;
    let tools = f
        .gateway
        .model_requests()
        .first()
        .map(|request| request.body["tools"].to_string())
        .ok_or("no model request")?;
    f.gateway.shutdown().await?;
    Ok(tools)
}

// TEST: RT-I-106
#[tokio::test]
async fn rt_i_106_a_desktop_task_is_offered_to_save_its_screen() -> TestResult {
    let plain = session()?;
    let mut desktop = serde_json::to_value(&plain)?;
    desktop["environment"] = json!({
        "template": "desktop", "digest": format!("sha256:{}", "a".repeat(64)),
        "capabilities": ["shell", "python", "node", "build", "browser", "desktop"],
    });
    let desktop = ClientFrame::parse(&serde_json::to_vec(&desktop)?)?;
    let tools = offered(desktop).await?;
    assert!(tools.contains("save_screen"), "{tools}");
    let tools = offered(plain).await?;
    assert!(!tools.contains("save_screen"), "{tools}");
    Ok(())
}
