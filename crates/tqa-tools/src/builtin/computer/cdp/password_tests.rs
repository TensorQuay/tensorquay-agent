//! TOOL-U-179 (18.7.0): where the browser's page shows password fields is only said while it can be: not while a dialog
//! has the page paused, not where a panel moved the page in its window. A child of the browser driver's tests, sharing
//! their fake browser.
use super::*;
use crate::builtin::computer::{
    driver::{Passwords, Unsure},
    raster::Rect,
};

/// An upright quad.
fn upright(left: i32, top: i32, right: i32, bottom: i32) -> Value {
    json!([left, top, right, top, right, bottom, left, bottom])
}

/// The page's answers with a password field at (10, 10), in a window whose page is `width` wide of 1,280.
fn sign_in(width: u32) -> Vec<(&'static str, Value)> {
    let mut answers = page_answers();
    answers.retain(|(method, _)| *method != "Runtime.evaluate");
    answers.push((
        "Runtime.evaluate",
        json!({"result": {"type": "object", "value": [0, 0, 1280, 800, width, 713, 0, 0, 1]}}),
    ));
    answers.push((
        "DOMSnapshot.captureSnapshot",
        json!({"strings": ["type", "password"], "documents": [{
            "nodes": {"backendNodeId": [1], "attributes": [[0, 1]]},
            "layout": {"nodeIndex": [0], "bounds": [[10, 10, 100, 20]]},
        }]}),
    ));
    answers.push((
        "DOM.getContentQuads",
        json!({"quads": [upright(10, 10, 110, 30)]}),
    ));
    answers
}

async fn found(
    answers: Vec<(&'static str, Value)>,
    events: Vec<(&'static str, Value)>,
) -> Result<Passwords, Box<dyn std::error::Error>> {
    let (endpoint, _browser) = fake_browser_with(answers, events).await?;
    let driver = Browser::over(Client::connect(&endpoint).await?);
    let asked = driver.password_fields();
    Ok(
        tokio::time::timeout(std::time::Duration::from_secs(3), asked)
            .await
            .map_err(|_| "the question waited on a page the dialog paused")??,
    )
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_page_says_its_password_fields_only_where_it_is_sure() -> TestResult {
    let plain = found(sign_in(1280), Vec::new()).await?;
    assert_eq!((plain.fields.len(), plain.unsure), (1, None));
    assert_eq!(plain.window, "page-1");
    // A side panel beside the page.
    let beside = found(sign_in(920), Vec::new()).await?;
    assert_eq!(beside.unsure, Some(Unsure::NoPlace));
    // No page is left (its last tab was closed): nothing of it is on the screen.
    let closed = vec![("Target.getTargets", json!({"targetInfos": []}))];
    assert_eq!(found(closed, Vec::new()).await?, Passwords::default());
    Ok(())
}

// TEST: TOOL-U-186
/// The page that opened last isn't the only one in sight: developer tools open beside the page, a second window, or the
/// person goes back to an earlier tab.
#[tokio::test]
async fn tool_u_186_every_page_in_sight_is_asked() -> TestResult {
    let two = |last: &str, first: &str| {
        let mut answers = sign_in(1280);
        answers.retain(|(method, _)| !matches!(*method, "Runtime.evaluate" | "Target.getTargets"));
        answers.push((
            "Target.getTargets",
            json!({"targetInfos": [{"targetId": "page-1", "type": "page"}, {"targetId": "page-2", "type": "page"}]}),
        ));
        for sight in [last, first] {
            answers.push((
                "Runtime.evaluate",
                json!({"result": {"value": [0, 0, 1280, 800, 1280, 713, 0, 0, 1, sight]}}),
            ));
            // One in sight is asked for the fields that show their text now, too.
            let once = ("Runtime.evaluate", json!({"result": {"value": 0}}));
            answers.extend((sight == "visible").then_some(once));
        }
        answers
    };
    for (last, first, fields) in [
        ("visible", "visible", 2),
        ("hidden", "visible", 1),
        ("visible", "hidden", 1),
        ("hidden", "hidden", 0),
    ] {
        let seen = found(two(last, first), Vec::new()).await?;
        assert_eq!(
            (seen.fields.len(), seen.unsure),
            (fields, None),
            "{last}, {first}"
        );
        assert_eq!(seen.window, "page-2");
    }
    // The earlier page never answers: whether it shows a password isn't known.
    let mut silent = two("visible", "visible");
    silent.truncate(silent.len() - 2);
    silent.push(("Runtime.evaluate", json!("hang")));
    let seen = found(silent, Vec::new()).await?;
    assert_eq!(seen.unsure, Some(Unsure::Unanswered));
    Ok(())
}

/// A page with a frame that another process holds, 400 × 200 at (100, 50) on the page and `inner` pixels wide itself,
/// with a password field at (10, 20) in it; `holder` is the frame's content on the page.
fn with_frame(inner: u32, holder: &Value) -> Vec<(&'static str, Value)> {
    let mut answers = page_answers();
    answers.retain(|(method, _)| !matches!(*method, "Runtime.evaluate" | "Target.attachToTarget"));
    let snapshot = |name: &str| {
        json!({"strings": ["type", "password", name], "documents": [{
            "nodes": {"backendNodeId": [1], "nodeName": [2], "attributes": [if name == "INPUT" { json!([0, 1]) } else { json!([]) }]},
            "layout": {"nodeIndex": [0]},
        }]})
    };
    answers.extend([
        ("Target.attachToTarget", json!({"sessionId": "session-1"})),
        ("Target.attachToTarget", json!({"sessionId": "session-2"})),
        (
            "Runtime.evaluate",
            json!({"result": {"value": [0, 0, 1280, 800, 1280, 713, 0, 0, 1, "visible"]}}),
        ),
        ("Runtime.evaluate", json!({"result": {"value": 0}})),
        (
            "Runtime.evaluate",
            json!({"result": {"value": [inner, inner / 2]}}),
        ),
        ("Runtime.evaluate", json!({"result": {"value": 0}})),
        ("DOMSnapshot.captureSnapshot", snapshot("IFRAME")),
        ("DOMSnapshot.captureSnapshot", snapshot("INPUT")),
        ("DOM.getContentQuads", json!({"quads": [holder]})),
        (
            "DOM.getContentQuads",
            json!({"quads": [upright(10, 20, 110, 40)]}),
        ),
        ("DOM.getBoxModel", json!({"model": {"content": holder}})),
        ("DOM.describeNode", json!({"node": {"frameId": "frame-1"}})),
    ]);
    answers
}

// TEST: TOOL-U-186
#[tokio::test]
async fn tool_u_186_a_frame_of_another_process_is_asked_where_it_stands() -> TestResult {
    let upright_frame = upright(100, 50, 500, 250);
    // The window's toolbar is 87 pixels high, and a cover goes 2 pixels past its field.
    for (inner, place) in [
        (400, Rect::new(108, 155, 104, 24)),
        // The page shows it at twice its size.
        (200, Rect::new(118, 175, 204, 44)),
    ] {
        let seen = found(with_frame(inner, &upright_frame), Vec::new()).await?;
        assert_eq!((seen.fields.first().copied(), seen.unsure), (place, None));
    }
    // Cut to what the frame shows of it: its right half stands outside.
    let narrow = found(with_frame(60, &upright(100, 50, 160, 80)), Vec::new()).await?;
    assert_eq!(
        narrow.fields,
        Rect::new(108, 155, 54, 14).into_iter().collect::<Vec<_>>()
    );
    // Turned: where its field stands isn't known.
    let turned = json!([120, 50, 500, 60, 480, 250, 100, 240]);
    let seen = found(with_frame(400, &turned), Vec::new()).await?;
    assert_eq!(seen.unsure, Some(Unsure::NoPlace));
    // Out of the page's sight: it isn't asked.
    let mut below = with_frame(400, &upright(100, 900, 500, 1100));
    below.retain(|(method, _)| *method != "DOM.describeNode");
    assert_eq!(found(below, Vec::new()).await?.unsure, None);
    // It can't be attached to, or never answers.
    let mut lost = with_frame(400, &upright_frame);
    lost.retain(|(method, answer)| {
        *method != "Target.attachToTarget" || answer["sessionId"] == "session-1"
    });
    lost.push(("Target.attachToTarget", json!("error")));
    let mut silent = with_frame(400, &upright_frame);
    let second = silent
        .iter()
        .rposition(|(method, _)| *method == "DOMSnapshot.captureSnapshot")
        .ok_or("no second snapshot")?;
    silent[second].1 = json!("hang");
    for answers in [lost, silent] {
        let seen = found(answers, Vec::new()).await?;
        assert_eq!(seen.unsure, Some(Unsure::Unanswered));
    }
    Ok(())
}

// TEST: TOOL-U-186
/// The page made its password input a text field, and the memory beside the page still knows it.
#[tokio::test]
async fn tool_u_186_a_field_that_was_a_password_is_covered_as_text() -> TestResult {
    let mut answers = sign_in(1280);
    answers.retain(|(method, _)| *method != "Runtime.evaluate");
    answers.extend([
        (
            "Runtime.evaluate",
            json!({"result": {"value": [0, 0, 1280, 800, 1280, 713, 0, 0, 1]}}),
        ),
        ("Runtime.evaluate", json!({"result": {"value": 1}})),
        (
            "Runtime.evaluate",
            json!({"result": {"objectId": "field-1"}}),
        ),
        (
            "DOM.getContentQuads",
            json!({"quads": [upright(10, 50, 110, 70)]}),
        ),
    ]);
    let seen = found(answers, Vec::new()).await?;
    let places: Vec<_> = [95, 135]
        .into_iter()
        .filter_map(|y| Rect::new(8, y, 104, 24))
        .collect();
    assert_eq!(seen.fields, places);
    Ok(())
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_page_with_a_dialog_open_is_not_sure() -> TestResult {
    let opening = || {
        json!({"method": "Page.javascriptDialogOpening", "sessionId": "session-1",
               "params": {"message": "Sure?", "type": "alert", "url": "about:blank"}})
    };
    // It was open already.
    let before = found(sign_in(1280), vec![("Page.enable", opening())]).await?;
    // It opens while the page is read, which then never answers.
    let mut answers = sign_in(1280);
    answers.retain(|(method, _)| *method != "Runtime.evaluate");
    answers.push(("Runtime.evaluate", json!("hang")));
    let during = found(answers, vec![("Runtime.evaluate", opening())]).await?;
    for found in [before, during] {
        assert_eq!(found.unsure, Some(Unsure::Dialog));
        assert!(found.fields.is_empty());
    }
    Ok(())
}
