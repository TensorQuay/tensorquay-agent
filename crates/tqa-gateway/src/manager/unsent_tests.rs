use super::{message, typed};
use crate::task_messages::Why;
use tqa_types::{ClientFrame, ConversationId, TurnOrigin};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn frame(origin: Option<TurnOrigin>) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&ClientFrame::UserMessage {
        text: "words".into(),
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: origin.map(Box::new),
        left_out: None,
    })?)
}

// TEST: GW-U-342
/// Of what waits, only another task's message is told to its sender: a person's words, a watcher's report, a notice and a
/// turn that can't be read are not one. And only a person's words, or what can't be read, count as typed.
#[test]
fn gw_u_342_only_another_tasks_message_is_told_to_its_sender() -> Result<()> {
    let task: ConversationId = Uuid::nil().to_string().parse()?;
    let shop: ConversationId = Uuid::max().to_string().parse()?;
    let from_shop = frame(Some(TurnOrigin::Task {
        task: shop.clone(),
        title: "Shop".into(),
        hop: 3,
    }))?;
    let watcher = frame(Some(TurnOrigin::Watcher {
        watcher: "w1".into(),
    }))?;
    let words = frame(None)?;
    let told = |key: &str, frame: Option<&[u8]>| {
        message(&task, (key, Uuid::nil()), frame, Why::NotStarted)
    };
    let one = told("task-message:x", Some(&from_shop)).ok_or("another task's message")?;
    assert_eq!((&one.sender, &one.target, one.hop), (&shop, &task, 3));
    assert_eq!(
        (one.key.as_str(), one.why),
        ("task-message:x", Why::NotStarted)
    );
    assert!(told("task-undelivered:answer:x:1", Some(&from_shop)).is_none());
    assert!(told("watcher-wake:x:1", Some(&watcher)).is_none());
    assert!(told("m-1", Some(&words)).is_none());
    assert!(told("m-2", None).is_none());

    assert!(typed(Some(&words)) && typed(None));
    assert!(!typed(Some(&watcher)) && !typed(Some(&from_shop)));
    Ok(())
}
