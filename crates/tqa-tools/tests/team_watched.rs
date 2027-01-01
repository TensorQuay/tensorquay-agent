//! TOOL-U-176 (F193): a lead that watches keeps its files past its turn's end, so a helper on them can't start. It reads so
//! as it starts or brings back the helper, and when it waits for the team, with what lets the helper start.
//! TOOL-U-195: a helper whose environment is being prepared reads as such, not as one that waits for a slot.
#[path = "support/context.rs"]
mod support;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tqa_tools::builtin::team::{ReadAnswer, TeamClient, TeamFailure, TeamRole, tools_for_role};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A gateway that answers a start and a read with fixed values; the other calls aren't made here.
struct Fixed {
    start: Value,
    read: Value,
}

#[async_trait]
impl TeamClient for Fixed {
    async fn start(
        &self,
        _: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        Ok(self.start.clone())
    }
    async fn post(
        &self,
        _: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        Err(TeamFailure::new("unused", "unused"))
    }
    async fn take_files(
        &self,
        _: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        Err(TeamFailure::new("unused", "unused"))
    }
    async fn done(
        &self,
        _: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        Err(TeamFailure::new("unused", "unused"))
    }
    async fn stop_member(
        &self,
        _: &str,
        _: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        Err(TeamFailure::new("unused", "unused"))
    }
    async fn transcript(
        &self,
        _: &str,
        _: (Option<u64>, Option<u32>),
        _: &str,
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        Ok(self.read.clone())
    }
    async fn read(
        &self,
        _: (Option<u32>, Option<u32>),
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<ReadAnswer, TeamFailure> {
        Ok(self.read.clone())
    }
}

/// What the lead reads from `tool`, called with `args`, when the gateway answers `answer`.
async fn reads(
    tool: &str,
    args: Value,
    answer: Value,
) -> Result<String, Box<dyn std::error::Error>> {
    let fixture = tqa_testkit::workspace_fixture()?;
    let cx = support::context(&fixture);
    let fixed = Fixed {
        start: answer.clone(),
        read: answer,
    };
    let tools = tools_for_role(Arc::new(fixed), TeamRole::Lead);
    let tool = tools
        .iter()
        .find(|offered| offered.spec().name.as_str() == tool)
        .ok_or("no such tool")?;
    Ok(tool.call(args, &cx).await?.text)
}

const ONE: &str = "Helper editor can't start while your watcher w2 runs: a watching task keeps its files, also after its \
                   turn ends. Stop editor with stop_member and start a helper under a new role word with workspace \
                   own_copy; or, if the watcher's work is done, stop it (tqa-watch --stop w2) and end your turn.";

fn start(more: &Value) -> Value {
    let mut answer = json!({"member": {"name": "editor", "workspace": "my_files"}, "seq": 3, "lead_tools": true});
    if let (Some(answer), Some(more)) = (answer.as_object_mut(), more.as_object()) {
        answer.extend(more.clone());
    }
    answer
}

// TEST: TOOL-U-190
#[tokio::test]
async fn tool_u_190_an_older_or_unknown_queue_reason_keeps_the_existing_words() -> TestResult {
    for now in [
        json!({"state": "queued"}),
        json!({"state": "queued", "reason": "future_reason"}),
    ] {
        let read = reads(
            "read_helper",
            json!({"name": "editor", "since": null, "limit": null}),
            json!({"now": now, "events": [], "last_seq": 0, "more": false}),
        )
        .await?;
        assert_eq!(
            read.lines().next(),
            Some("editor is queued: it starts when a slot frees.")
        );
    }
    Ok(())
}

// TEST: TOOL-U-190
#[tokio::test]
async fn tool_u_190_the_lead_reads_each_known_wait() -> TestResult {
    // Inject queued answers to exercise both formatters. An own copy normally starts as
    // "starting"; the lead learns its actual wait later through read_helper.
    let args = json!({"role": "editor", "workspace": "own_copy", "profile": null, "files": null,
                      "brief": {"objective": "Review the draft.", "output": "Notes.",
                                "sources": null, "boundaries": "Read only."}});
    for (reason, sentence) in [
        (
            "desktop_sessions",
            "editor is queued: waiting for a free Desktop.",
        ),
        ("slot", "editor is queued: waiting for a free slot."),
        (
            "workspace",
            "editor is queued: waiting for its turn on the files it works on. If those are yours, it starts once your turn ends.",
        ),
        (
            "own_limit",
            "editor is queued: waiting for one of this person's tasks to finish.",
        ),
        (
            "own_sandbox",
            "editor is starting: another idle environment of the same person closes first to make room.",
        ),
        ("starting", "editor is starting."),
    ] {
        let answer = start(
            &json!({"member": {"name": "editor", "workspace": "own_copy",
                                               "state": "queued", "reason": reason}}),
        );
        let started = reads("start_member", args.clone(), answer).await?;
        assert!(started.ends_with(sentence), "{started}");
        let read = reads(
            "read_helper",
            json!({"name": "editor", "since": null, "limit": null}),
            json!({"now": {"state": "queued", "reason": reason}, "events": [], "last_seq": 0, "more": false}),
        )
        .await?;
        assert_eq!(read.lines().next(), Some(sentence));
    }
    // On the lead's own files it is the lead's turn that it waits for.
    let answer = start(
        &json!({"member": {"name": "editor", "workspace": "my_files",
                                          "state": "queued", "reason": "workspace"}}),
    );
    let started = reads("start_member", args, answer).await?;
    assert!(
        started.ends_with("editor is queued: waiting for its turn on your files."),
        "{started}"
    );
    Ok(())
}

// TEST: TOOL-U-195
#[tokio::test]
async fn tool_u_195_the_lead_reads_that_a_helpers_environment_is_being_prepared() -> TestResult {
    let sentence = "editor is queued: its environment is being prepared; it starts by itself.";
    let member = json!({"name": "editor", "workspace": "own_copy", "state": "queued", "reason": "environment_build"});
    let started = reads(
        "start_member",
        json!({"role": "editor", "workspace": "own_copy", "profile": null, "files": null,
               "brief": {"objective": "o", "output": "p", "sources": null, "boundaries": "b"}}),
        start(&json!({"member": member})),
    )
    .await?;
    assert!(started.ends_with(sentence), "{started}");
    let read = reads(
        "read_helper",
        json!({"name": "editor", "since": null, "limit": null}),
        json!({"now": {"state": "queued", "reason": "environment_build"}, "events": [], "last_seq": 0, "more": false}),
    )
    .await?;
    assert_eq!(read.lines().next(), Some(sentence));
    Ok(())
}

#[tokio::test]
async fn tool_u_176_a_watching_lead_reads_at_once_that_its_helper_waits() -> TestResult {
    let args = json!({"role": "editor", "workspace": "my_files", "profile": null, "files": null,
                      "brief": {"objective": "o", "output": "p", "sources": null, "boundaries": "b"}});
    let started =
        "Started helper editor (on your files); its brief is message 3. It reports to you.";
    let said = reads(
        "start_member",
        args.clone(),
        start(&json!({"watchers": ["w2"]})),
    )
    .await?;
    assert_eq!(said, format!("{started} {ONE}"));
    // Brought back, the same.
    let back =
        start(&json!({"watchers": ["w2"], "brought_back": true, "files": "keep", "round": 2}));
    let said = reads("start_member", args.clone(), back).await?;
    assert!(
        said.starts_with("Brought back editor for round 2"),
        "{said}"
    );
    assert!(said.ends_with(ONE), "{said}");
    // Without a watcher, and from a gateway that doesn't say, nothing more.
    for quiet in [json!({}), json!({"watchers": []})] {
        assert_eq!(
            reads("start_member", args.clone(), start(&quiet)).await?,
            started
        );
    }
    Ok(())
}

#[tokio::test]
async fn tool_u_176_a_watching_lead_isnt_told_that_ending_its_turn_is_enough() -> TestResult {
    let read = |watchers: Value| {
        json!({"messages": [], "last_seq": 3, "more": false,
               "hint": {"kind": "yield_files", "member": "editor", "watchers": watchers}})
    };
    let args = json!({"wait": 20, "limit": null});
    assert_eq!(
        reads("read_reports", args.clone(), read(json!(["w2"]))).await?,
        ONE
    );
    let two = reads("read_reports", args, read(json!(["w1", "w2"]))).await?;
    assert!(two.contains("while your watchers w1, w2 run:"), "{two}");
    assert!(
        two.contains("if the watchers' work is done, stop each (tqa-watch --stop w1)"),
        "{two}"
    );
    Ok(())
}

// Decided on 25 Dec 2026: a person had a reason for that watcher, and it runs until it is stopped. An agent must not read
// this as an invitation to end it.
#[tokio::test]
async fn tool_u_176_the_way_that_keeps_the_watcher_comes_first() -> TestResult {
    let args = json!({"wait": 20, "limit": null});
    for watchers in [json!(["w1"]), json!(["w1", "w2"])] {
        let hint = json!({"kind": "yield_files", "member": "editor", "watchers": watchers});
        let answer = json!({"messages": [], "last_seq": 3, "more": false, "hint": hint});
        let said = reads("read_reports", args.clone(), answer).await?;
        let keeps = said.find("own_copy").ok_or("no copy")?;
        let condition = said.find("work is done").ok_or("no condition")?;
        let stops = said.find("tqa-watch --stop").ok_or("no stop")?;
        assert!(keeps < condition && condition < stops, "{said}");
    }
    Ok(())
}
