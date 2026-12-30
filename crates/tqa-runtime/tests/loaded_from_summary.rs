//! RT-I-119: a gateway that knows what stands before a long task's last summary gives the task from there on, and the runtime
//! reads no more than that. What the gateway says is held against what follows: one that doesn't fit costs a second reading,
//! never a wrong request.
#[path = "support/long_journal.rs"]
mod long_journal;
#[path = "support/fixture.rs"]
mod support;
use long_journal::*;
use support::*;
use tqa_types::{
    Event, HISTORY_FROM_SUMMARY_REVISION, HISTORY_HEAD_FORM, HistoryHead, Seq, ServerFrame,
};

/// What stands before the last summary of `frames`.
fn head(frames: &[ServerFrame]) -> Fallible<HistoryHead> {
    let cut = tqa_context::from_summary(frames).ok_or("it wasn't cut")?;
    match cut.into_iter().next() {
        Some(ServerFrame::Event {
            event: Event::HistoryHead(head),
            ..
        }) => Ok(*head),
        _ => Err("no head".into()),
    }
}

/// The first request of a runtime that started on `whole`, and how many pages it read before.
async fn asked(
    whole: &[ServerFrame],
    revision: u16,
    given: Option<(u32, Seq, serde_json::Value)>,
) -> Fallible<(String, usize)> {
    let f = Fixture::with_history(vec![answer()], whole.to_vec()).await?;
    f.gateway.set_bound(true);
    announces(&f, Some(revision))?;
    f.gateway.set_history_head(given);
    let mut deps = f.deps()?;
    deps.limits.history_page = 20;
    deps.limits.history_page_sized = 20;
    // The history file would be made from the same pages, beside the run.
    deps.limits.filed_beside_from = 1;
    let runtime = tqa_runtime::Runtime::new(deps)?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let token = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(token).await });
    f.gateway.wait_for_registrations(1).await?;
    // The runtime's own first event: its history is loaded.
    let before = completed(&f);
    wait_for(|| pages_asked(&f) > 0).await?;
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) > before).await?;
    let pages = pages_asked(&f);
    let request = f.gateway.model_requests()[0].body["messages"].to_string();
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok((request, pages))
}

// TEST: RT-I-119
/// The same request as from the whole, for a fraction of the pages. A gateway of before isn't asked for it: it would refuse.
#[tokio::test]
async fn rt_i_119_a_long_task_is_loaded_from_its_last_summary_on() -> TestResult {
    let whole = journal(20)?;
    let head = head(&whole)?;
    let given = Some((HISTORY_HEAD_FORM, head.begin, serde_json::to_value(&head)?));
    let (wanted, all) = asked(&whole, HISTORY_FROM_SUMMARY_REVISION - 1, given.clone()).await?;
    let (request, few) = asked(&whole, HISTORY_FROM_SUMMARY_REVISION, given).await?;
    assert_eq!(request, wanted);
    let pages = whole.len() / 20;
    assert!(all > pages, "control: {all} of {pages} pages");
    // The making of the history file, beside the run, may ask for some of its own.
    assert!(few < all, "{few} pages, {all} for the whole");
    Ok(())
}

// TEST: RT-I-119
/// A head of another form, one that begins at another message, one with a summary that isn't there, one that can't be read, and
/// none at all: the task answers as from the whole.
#[tokio::test]
async fn rt_i_119_a_head_that_does_not_fit_costs_only_time() -> TestResult {
    let whole = journal(6)?;
    let right = head(&whole)?;
    let earlier = head(&whole[..whole.len() / 2])?;
    let value = |head: &HistoryHead| serde_json::to_value(head);
    let (wanted, _) = asked(&whole, HISTORY_FROM_SUMMARY_REVISION, None).await?;
    // Late is right too: it only reads more.
    let late = (HISTORY_HEAD_FORM, earlier.begin, value(&earlier)?);
    let mut elsewhere = right.clone();
    elsewhere.begin = right.begin.next().ok_or("no next")?;
    let mut unsummed = right.clone();
    unsummed.left_out = vec![tqa_types::LeftOutPart {
        from: Seq::from(1),
        through: Seq::from(3),
    }];
    let mut other_form = value(&right)?;
    other_form["first_message"] = serde_json::Value::Null;
    for (what, given) in [
        ("late", late),
        (
            "elsewhere",
            (HISTORY_HEAD_FORM, elsewhere.begin, value(&elsewhere)?),
        ),
        (
            "at another event",
            (HISTORY_HEAD_FORM, elsewhere.begin, value(&right)?),
        ),
        (
            "of another choice",
            (HISTORY_HEAD_FORM, right.begin, value(&unsummed)?),
        ),
        (
            "another form",
            (HISTORY_HEAD_FORM + 1, right.begin, other_form),
        ),
        (
            "unreadable",
            (
                HISTORY_HEAD_FORM,
                right.begin,
                serde_json::json!({"begin": "x"}),
            ),
        ),
    ] {
        let (request, _) = asked(&whole, HISTORY_FROM_SUMMARY_REVISION, Some(given)).await?;
        assert_eq!(request, wanted, "{what}");
    }
    Ok(())
}

// TEST: RT-I-119
/// A choice that needs what stands before the last summary costs one reading of the task and not two: the first page names every
/// choice, so nothing is let go that the last one needs. An older gateway's runtime finds that out only as it reads.
#[tokio::test]
async fn rt_i_119_a_choice_far_back_is_loaded_in_one_reading() -> TestResult {
    let mut whole = journal(20)?;
    let parts = serde_json::from_value(part(&whole, 3, None)?)?;
    add(&mut whole, None, None, Event::HistoryLeftOut { parts });
    let (wanted, all) = asked(&whole, HISTORY_FROM_SUMMARY_REVISION - 1, None).await?;
    let (request, few) = asked(&whole, HISTORY_FROM_SUMMARY_REVISION, None).await?;
    assert_eq!(request, wanted);
    let reading = whole.len().div_ceil(20);
    assert!(all > 2 * reading, "control: {all} pages of {reading}");
    // One reading, and one for the history file that is made beside the run.
    assert!(
        few <= 2 * reading + 3,
        "{few} pages, {reading} for one reading"
    );
    Ok(())
}
