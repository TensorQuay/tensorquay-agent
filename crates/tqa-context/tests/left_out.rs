//! CTX-U-024 to CTX-U-030: a part of the task that its person left out (`history.left_out`, revision 19)
//! doesn't reach the model in any form, and one line says where the person went back to. The journal keeps everything.
//! Each test first shows that the word IS there without the choice, so that nothing passes by never having held it.
#[path = "support/left_out_journal.rs"]
mod left_out_journal;
use left_out_journal::*;
use serde_json::{Value, json};
use tqa_context::{
    COMPACTION_SUMMARY_PREFIX, DEDUPE_MIN_BYTES, Message, RUN_NOTES_PREFIX, Role, plan_compaction,
    project, resume_point,
};
use tqa_types::{Event, ServerFrame};

fn seams(messages: &[Message]) -> Vec<&str> {
    messages
        .iter()
        .filter(|message| message.text.contains("The person went back to this point."))
        .map(|message| message.text.as_str())
        .collect()
}
fn summaries(messages: &[Message]) -> Vec<&str> {
    messages
        .iter()
        .filter(|message| message.text.starts_with(COMPACTION_SUMMARY_PREFIX))
        .map(|message| message.text.as_str())
        .collect()
}
/// What the model gets when the part never was: `messages` with the line before the newest message.
fn with_seam(mut messages: Vec<Message>, line: &str) -> Vec<Message> {
    let at = messages.len().saturating_sub(1);
    messages.insert(at, Message::new(Role::System, line));
    messages
}

// TEST: CTX-U-024
#[test]
fn ctx_u_024_a_left_out_part_is_as_if_it_had_never_been() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let mut never = journal.clone();
    let from = journal.ask(&format!("Say {WORD}"));
    journal.read("recipe.txt", &format!("{WORD}: almonds"));
    // The runtime's own nudges are part of it too.
    journal.write(
        None,
        &json!({"type":"budget.warning","budget":"no_progress","used":3,"limit":3}),
    );
    journal.answer(&format!("{WORD} it is"), &format!("{WORD}?"));
    let through = journal.last();

    let mut kept = journal.clone();
    kept.ask("three");
    assert!(kept.tells(WORD)? && kept.tells("Recent steps repeated")?);

    journal.leave_out(&[(from, through)]);
    journal.ask("three");
    never.ask("three");
    assert_eq!(journal.messages()?, with_seam(never.messages()?, SEAM));
    Ok(())
}

// TEST: CTX-U-024
#[test]
fn ctx_u_024_a_refusal_tried_again_goes_whole_and_so_does_a_first_message() -> TestResult {
    // Refused, and refused again as she had first just tried again: one part holds both.
    let mut journal = Journal::default();
    journal.turn("one");
    let mut never = journal.clone();
    let from = journal.ask(&format!("Say {WORD}"));
    journal.fails("http 400", Some("refused"));
    journal.ask(&format!("Say {WORD}, please"));
    journal.fails("http 400", Some("refused"));
    journal.leave_out(&[(from, journal.last())]);
    journal.ask("other words");
    never.ask("other words");
    assert_eq!(journal.messages()?, with_seam(never.messages()?, SEAM));

    // The task's very first message: only the line and the new words are left.
    let mut first = Journal::default();
    first.ask(&format!("Say {WORD}"));
    first.fails("http 400", Some("refused"));
    first.leave_out(&[(1, first.last())]);
    first.ask("other words");
    assert_eq!(
        first.messages()?,
        [
            Message::new(Role::System, SEAM),
            Message::new(Role::User, "other words")
        ]
    );
    Ok(())
}

// TEST: CTX-U-024
#[test]
fn ctx_u_024_the_last_choice_decides() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let two = journal.turn("two");
    let three = journal.turn("three");
    journal.leave_out(&[(three, journal.last())]);
    journal.turn("four");
    assert!(journal.tells("what two.txt says")? && !journal.tells("what three.txt says")?);
    // Further back: the earlier choice and all since then are inside the new part, with one line, not two.
    journal.leave_out(&[(two, journal.last())]);
    journal.ask("five");
    for gone in ["two", "three", "four"] {
        assert!(
            !journal.tells(&format!("what {gone}.txt says"))?,
            "{gone} is still there"
        );
    }
    let messages = journal.messages()?;
    assert!(journal.tells("what one.txt says")?);
    assert_eq!(seams(&messages), [SEAM]);
    Ok(())
}

// TEST: CTX-U-024
#[test]
fn ctx_u_024_a_part_the_journal_does_not_hold_is_refused() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.turn("two");
    let last = journal.last();
    for (why, part) in [
        ("it reaches past its own event", (from, last + 5)),
        ("it doesn't begin at a message", (from + 2, last)),
        ("it ends inside a run", (from, last - 2)),
    ] {
        let mut wrong = journal.clone();
        wrong.leave_out(&[part]);
        wrong.ask("three");
        // Read as frames, refused as a history: never passed over in silence, which would send everything.
        let frames = wrong.read_back()?;
        assert!(project(&frames).is_err(), "accepted although {why}");
    }
    Ok(())
}

/// The same frames, each choice replaced by an event that says nothing to a reader of the history.
fn never_read(frames: &[ServerFrame]) -> Vec<ServerFrame> {
    let mut frames = frames.to_vec();
    for frame in &mut frames {
        if let ServerFrame::Event { event, .. } = frame
            && serde_json::to_value(&*event).is_ok_and(|event| event["type"] == "history.left_out")
        {
            *event = Event::PermissionResolved {};
        }
    }
    frames
}

// TEST: CTX-U-024
#[test]
fn ctx_u_024_bringing_everything_back_ends_a_choice_that_could_not_be_read() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.turn("two");
    let mut never = journal.clone();
    // The choice reaches past the journal, so nothing is sent; the task must not be dead for good.
    journal.leave_out(&[(from, journal.last() + 5)]);
    let mut stuck = journal.clone();
    stuck.ask("three");
    let frames = stuck.read_back()?;
    assert!(project(&frames).is_err() && plan_compaction(&frames).is_err());
    // Which run is open doesn't hang on the choice: the runtime comes up on it and can say why the run fails (RT-I-102).
    assert_eq!(resume_point(&frames)?, resume_point(&never_read(&frames))?);
    // Only the last choice is read: an empty one stands for itself, whatever the one before it said.
    journal.leave_out(&[]);
    journal.ask("three");
    never.ask("three");
    assert_eq!(journal.messages()?, never.messages()?);
    Ok(())
}

// TEST: CTX-U-025
#[test]
fn ctx_u_025_no_result_thinking_picture_or_page_of_it_is_left() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.ask_with("Look at these", &["uploads/holiday.png"]);
    journal.calls("read_file", &[("notes.txt", "result-word")]);
    journal.calls("view_image", &[("beach.png", "picture-word")]);
    journal.calls("read_pdf", &[("plan.pdf", "page-word")]);
    let step = journal.begin();
    journal.write(
        step,
        &json!({"type":"reasoning.delta","text":"thinking-word"}),
    );
    let item = json!({"type":"reasoning","id":"state-word","encrypted_content":"e30="}).to_string();
    journal.write(
        step,
        &json!({"type":"reasoning.state","protocol":"openai_responses","route":"local",
            "model":"m","bytes":item.len(),"item":item}),
    );
    // Thinking goes to the model only with the answer behind it (CTX-U-046).
    journal.write(step, &json!({"type":"text.delta","text":"There."}));
    journal.write(
        step,
        &json!({"type":"model.completed","step":step,"attempt":1,"finish_reason":"stop"}),
    );
    journal.write(
        step,
        &json!({"type":"step.completed","step":step,"duration_ms":1}),
    );
    let run = journal.run.clone();
    journal.write(None, &json!({"type":"run.completed","run_id":run}));
    let words = [
        "result-word",
        "picture-word",
        "page-word",
        "thinking-word",
        "state-word",
        // The pictures and pages a request adds are found by their calls and by the message's attachments.
        "beach.png",
        "plan.pdf",
        "holiday.png",
    ];
    let mut kept = journal.clone();
    kept.ask("three");
    for word in words {
        assert!(kept.tells(word)?, "{word} never was there");
    }

    journal.leave_out(&[(from, journal.last())]);
    journal.ask_with("three", &["uploads/new.png"]);
    for word in words {
        assert!(!journal.tells(word)?, "{word} reaches the model");
    }
    let now = journal.projection()?;
    assert_eq!(now.attachments, ["uploads/new.png"]);
    let current = now
        .current_user
        .and_then(|index| now.messages.get(index))
        .ok_or("no current message")?;
    assert!(current.text.starts_with("three"), "{}", current.text);
    Ok(())
}

// TEST: CTX-U-025
#[test]
fn ctx_u_025_a_result_read_again_inside_it_stays_whole_before_it() -> TestResult {
    // An earlier copy of the same output is replaced by a word pointing at the later one (CTX-U-012): that one is gone.
    let long = "the same long file ".repeat(DEDUPE_MIN_BYTES / 8);
    let mut journal = Journal::default();
    journal.ask("one");
    journal.read("long.txt", &long);
    journal.answer("read", "");
    let from = journal.ask("two");
    journal.read("long.txt", &long);
    journal.answer("read again", "");
    let copies = |journal: &Journal| -> Fallible<usize> {
        Ok(journal
            .messages()?
            .iter()
            .filter(|message| message.text == long)
            .count())
    };
    let mut kept = journal.clone();
    kept.ask("three");
    assert!(copies(&kept)? == 1 && kept.tells("same output as the later result")?);

    journal.leave_out(&[(from, journal.last())]);
    journal.ask("three");
    assert_eq!(copies(&journal)?, 1);
    assert!(
        !journal.tells("same output as the later result")?,
        "it points at a call the model doesn't have"
    );
    Ok(())
}

/// Three turns, a fourth with the word, and a fifth whose run summarised all four; the fourth turn's sequence.
fn summarised(older: bool) -> (Journal, usize) {
    let mut journal = Journal::default();
    journal.turn("one");
    let end_of_one = journal.last();
    journal.turn("two");
    journal.ask("three");
    if older {
        journal.summary(end_of_one, "the older summary");
    }
    journal.answer("answer to three", "");
    let from = journal.turn(WORD);
    let end_of_four = journal.last();
    journal.ask("five");
    journal.summary(end_of_four, &format!("the summary that tells of {WORD}"));
    journal.answer("answer to five", "");
    (journal, from)
}

// TEST: CTX-U-026
#[test]
fn ctx_u_026_a_summary_that_tells_of_it_does_not_count() -> TestResult {
    for older in [false, true] {
        let (mut journal, from) = summarised(older);
        let mut kept = journal.clone();
        kept.ask("six");
        assert!(kept.tells(&format!("the summary that tells of {WORD}"))?);

        journal.leave_out(&[(from, journal.last())]);
        journal.ask("six");
        assert!(!journal.tells(WORD)?, "older summary: {older}");
        let messages = journal.messages()?;
        let found = summaries(&messages);
        if older {
            // The one made from what is still in counts again, and the turns after it are whole.
            assert!(found.len() == 1 && found[0].contains("the older summary"));
            assert!(!journal.tells("what one.txt says")?);
        } else {
            assert!(found.is_empty(), "{found:?}");
            assert!(journal.tells("what one.txt says")?);
        }
        assert!(journal.tells("what two.txt says")? && journal.tells("answer to three")?);
    }
    Ok(())
}

// TEST: CTX-U-026
#[test]
fn ctx_u_026_a_new_summary_may_end_before_the_one_that_no_longer_counts() -> TestResult {
    let (mut journal, from) = summarised(false);
    journal.leave_out(&[(from, journal.last())]);
    journal.ask("six");
    // The end of turn two: before the uncounted summary's end, which would refuse it as out of order.
    let end_of_two = journal
        .frames
        .iter()
        .position(|frame| frame["event"]["text"] == "three")
        .ok_or("no turn three")?;
    journal.summary(end_of_two, "the new summary");
    let messages = journal.messages()?;
    let found = summaries(&messages);
    assert!(
        found.len() == 1 && found[0].contains("the new summary"),
        "{found:?}"
    );
    assert!(!journal.tells(WORD)? && !journal.tells("what two.txt says")?);
    assert!(journal.tells("answer to three")?);
    Ok(())
}

// TEST: CTX-U-026
#[test]
fn ctx_u_026_a_part_that_is_back_is_not_hidden_by_a_summary_made_without_it() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.turn(WORD);
    journal.leave_out(&[(from, journal.last())]);
    journal.turn("three");
    let end_of_three = journal.last();
    journal.ask("four");
    journal.summary(end_of_three, "the summary made without it");
    journal.answer("answer to four", "");
    let mut still_out = journal.clone();
    still_out.ask("five");
    assert!(still_out.tells("the summary made without it")? && !still_out.tells(WORD)?);

    journal.leave_out(&[]);
    journal.ask("five");
    assert!(
        journal.tells(&format!("what {WORD}.txt says"))?,
        "the part is back, but a summary that never knew it stands in its place"
    );
    assert!(!journal.tells("the summary made without it")?);

    // A summary made from everything counts again once everything is back.
    let (mut whole, from) = summarised(false);
    whole.leave_out(&[(from, whole.last())]);
    whole.turn("six");
    whole.leave_out(&[]);
    whole.ask("seven");
    assert!(whole.tells(&format!("the summary that tells of {WORD}"))?);
    Ok(())
}

// TEST: CTX-U-026
/// How much stays whole is counted in turns the model still has: three that were left out don't use up the room.
#[test]
fn ctx_u_026_the_next_summary_ends_where_it_would_have_without_the_detour() -> TestResult {
    let mut never = Journal::default();
    for n in 1..=9 {
        never.turn(&format!("turn-{n}"));
    }
    let mut detour = never.clone();
    let from = detour.last() + 1;
    for _ in 0..3 {
        detour.turn(WORD);
    }
    detour.leave_out(&[(from, detour.last())]);
    let plan = |journal: &mut Journal| -> Fallible<_> {
        journal.ask("ten");
        let plan = plan_compaction(&journal.read_back()?)?.ok_or("nothing to summarise")?;
        Ok((plan.through_seq, plan.replaced_text()))
    };
    assert_eq!(plan(&mut detour)?, plan(&mut never)?);
    Ok(())
}

// TEST: CTX-U-026
#[test]
fn ctx_u_026_the_next_summary_is_made_from_what_is_in() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    journal.turn("two");
    let from = journal.turn(WORD);
    let through = journal.last();
    for n in 4..=9 {
        journal.turn(&format!("turn-{n}"));
    }
    let everything = |journal: &Journal| -> Fallible<String> {
        let plan = plan_compaction(&journal.read_back()?)?.ok_or("nothing to summarise")?;
        // What the model is asked to summarise, what is kept if it can't, and what goes into the task's history file.
        Ok(format!(
            "{}{}{}",
            plan.input_text(1 << 20),
            serde_json::to_string(&plan.fallback)?,
            plan.replaced_text()
        ))
    };
    let mut kept = journal.clone();
    kept.ask("ten");
    assert!(everything(&kept)?.contains(WORD));

    journal.leave_out(&[(from, through)]);
    journal.ask("ten");
    let text = everything(&journal)?;
    assert!(!text.contains(WORD), "{text}");
    assert!(text.contains("what two.txt says"));
    Ok(())
}

/// Ana's folder of letters: two read in steps of their own, then `last` in one step, and then the request fails.
fn letters(last: &[(&str, Value)], reason: &str, failure: Option<&str>) -> Fallible<Vec<Message>> {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.ask("Sum up the letters");
    journal.read("letters/1.txt", "first-letter");
    journal.read("letters/2.txt", "second-letter");
    let calls: Vec<_> = last
        .iter()
        .map(|(tool, arguments)| (*tool, arguments.clone(), "last-words"))
        .collect();
    journal.call_all(&calls);
    journal.fails(reason, failure);
    journal.leave_out(&[(from, journal.last())]);
    journal.ask("Sum up the letters");
    journal.messages()
}
fn read_of(path: &str) -> (&'static str, Value) {
    ("read_file", json!({"path": path}))
}

// TEST: CTX-U-027
/// The sandbox was changed inside the part: the agent runs there now, whatever was left out.
#[test]
fn ctx_u_027_a_changed_environment_inside_a_left_out_part_stays_known() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.turn(WORD);
    journal.write(
        None,
        &json!({"type":"environment.changed","template":"minimal","capabilities":[]}),
    );
    journal.turn("three");
    let mut kept = journal.clone();
    journal.leave_out(&[(from, journal.last())]);
    let said = |journal: &mut Journal| -> Fallible<Vec<String>> {
        journal.ask("four");
        Ok(journal
            .messages()?
            .into_iter()
            .filter(|message| message.role == Role::System && message.text.contains("minimal"))
            .map(|message| message.text)
            .collect())
    };
    let before = said(&mut kept)?;
    assert_eq!(before.len(), 1, "it never was there");
    assert_eq!(said(&mut journal)?, before);
    assert!(!journal.tells(WORD)?);
    Ok(())
}

// TEST: CTX-U-028
/// The pinned run notes are the newest that the summary folded (CTX-U-033) from what is in; the file of notes itself keeps the
/// later ones.
#[test]
fn ctx_u_028_the_pinned_notes_are_those_from_before_the_part() -> TestResult {
    for earlier in [true, false] {
        let mut journal = Journal::default();
        journal.ask("one");
        if earlier {
            journal.notes("the plan has two steps");
        }
        journal.answer("answer to one", "");
        journal.turn("two");
        let end_of_two = journal.last();
        let from = journal.ask("three");
        journal.notes(&format!("the plan has {WORD}"));
        journal.answer("answer to three", "");
        let through = journal.last();
        // Notes are pinned beside a summary only: one of all that is in, so it ends before the part when that is left out.
        let asked = |mut journal: Journal, end: Option<usize>| -> Fallible<Vec<String>> {
            let end = end.unwrap_or_else(|| journal.last());
            journal.ask("four");
            journal.summary(end, "the summary");
            Ok(journal
                .messages()?
                .into_iter()
                .filter(|message| message.text.starts_with(RUN_NOTES_PREFIX))
                .map(|message| message.text)
                .collect())
        };
        let kept = asked(journal.clone(), None)?;
        assert!(kept.len() == 1 && kept[0].contains(WORD), "{kept:?}");

        journal.leave_out(&[(from, through)]);
        let left = asked(journal.clone(), Some(end_of_two))?;
        if earlier {
            assert!(
                left.len() == 1 && left[0].contains("two steps") && !left[0].contains(WORD),
                "{left:?}"
            );
        } else {
            assert!(left.is_empty(), "no notes are in, but {left:?}");
        }

        journal.leave_out(&[]);
        assert_eq!(asked(journal, None)?, kept, "brought back");
    }
    Ok(())
}

// TEST: CTX-U-029
/// A wrong press and Bring back at once: the next request is what it would have been without the detour.
#[test]
fn ctx_u_029_brought_back_at_once_nothing_is_different() -> TestResult {
    let mut never = Journal::default();
    never.ask("one");
    never.notes("the plan has two steps");
    never.answer("answer to one", "");
    never.turn("two");
    let end_of_two = never.last();
    let from = never.turn(WORD);
    let mut detour = never.clone();
    detour.leave_out(&[(from, detour.last())]);
    detour.leave_out(&[]);
    for journal in [&mut never, &mut detour] {
        journal.ask("three");
        journal.summary(end_of_two, "the summary");
    }
    assert!(detour.tells(WORD)?);
    assert_eq!(detour.messages()?, never.messages()?);
    Ok(())
}

// TEST: CTX-U-029
/// ADR-0048's second question: what was sent meanwhile stays, and all stands in time order.
#[test]
fn ctx_u_029_brought_back_later_it_stands_in_its_old_place() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.turn(WORD);
    journal.leave_out(&[(from, journal.last())]);
    journal.turn("three");
    journal.turn("four");
    journal.leave_out(&[]);
    journal.ask("five");
    let messages = journal.messages()?;
    let said: Vec<&str> = messages
        .iter()
        .filter(|message| message.role == Role::User)
        .map(|message| message.text.as_str())
        .collect();
    assert_eq!(said, ["one", WORD, "three", "four", "five"]);
    assert!(seams(&messages).is_empty());
    for text in ["one", WORD, "three", "four"] {
        let answer = format!("answer to {text}");
        let found = messages.iter().filter(|message| message.text == answer);
        assert_eq!(found.count(), 1, "{answer}");
    }
    Ok(())
}

// TEST: CTX-U-030
#[test]
fn ctx_u_030_after_a_refusal_the_line_names_what_was_just_read_and_nothing_else() -> TestResult {
    // A name is data: quoted, on one line, so that a file's name can't write a line of its own.
    let two = [read_of("letters/3.txt"), read_of("letters/\"4\"\n.txt")];
    let messages = letters(&two, "http 400", Some("refused"))?;
    // Only what came after the last request the provider accepted; the others had passed.
    let line = format!(
        "{SEAM} Don't read again unless the person asks for it: \"letters/3.txt\" and \"letters/\\\"4\\\"\\n.txt\"."
    );
    assert_eq!(seams(&messages), [line.as_str()]);
    let all = serde_json::to_string(&messages)?;
    for gone in [
        "letters/1.txt",
        "letters/2.txt",
        "first-letter",
        "last-words",
    ] {
        assert!(!all.contains(gone), "{gone} reaches the model");
    }
    Ok(())
}

// TEST: CTX-U-030
#[test]
fn ctx_u_030_a_page_is_named_without_its_query_and_a_command_never() -> TestResult {
    let long = format!("letters/{}.txt", "x".repeat(300));
    let mixed = [
        read_of(&long),
        (
            "fetch_url",
            json!({"url": format!("https://ana:pw@example.org/letters?q={WORD}#{WORD}")}),
        ),
        (
            "shell",
            json!({"command": format!("grep {WORD} letters/*")}),
        ),
        ("grep", json!({"pattern": WORD, "path": "letters"})),
    ];
    let messages = letters(&mixed, "http 400", Some("refused"))?;
    let line = format!(
        "{SEAM} Don't read again unless the person asks for it: \"{}…\", \"https://example.org/letters\" and what a command printed.",
        &long[..200]
    );
    assert_eq!(seams(&messages), [line.as_str()]);
    // The words that were refused are often in the command or the question itself: naming those would be refused again.
    assert!(!serde_json::to_string(&messages)?.contains(WORD));

    let command = [("shell", json!({"command": "cat letters/4.txt"}))];
    let messages = letters(&command, "http 400", Some("refused"))?;
    let line =
        format!("{SEAM} Don't read again unless the person asks for it: what a command printed.");
    assert_eq!(seams(&messages), [line.as_str()]);

    let many: Vec<_> = (10..23).map(|n| read_of(&format!("l/{n}.txt"))).collect();
    let messages = letters(&many, "http 400", Some("refused"))?;
    let found = seams(&messages);
    assert!(
        found.len() == 1 && found[0].ends_with("\"l/19.txt\" and 3 more."),
        "{found:?}"
    );
    Ok(())
}

// TEST: CTX-U-030
#[test]
fn ctx_u_030_what_was_read_before_a_second_refusal_is_still_named() -> TestResult {
    // Refused after the letter, and refused again when she had first just tried again: the second run read nothing.
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.ask("Sum up the letters");
    journal.read("letters/4.txt", "fourth-letter");
    journal.fails("http 400", Some("refused"));
    journal.ask("Sum up the letters");
    journal.fails("http 400", Some("refused"));
    journal.leave_out(&[(from, journal.last())]);
    journal.ask("Sum up the letters");
    let messages = journal.messages()?;
    let line = format!("{SEAM} Don't read again unless the person asks for it: \"letters/4.txt\".");
    assert_eq!(seams(&messages), [line.as_str()]);
    Ok(())
}

// TEST: CTX-U-030
#[test]
fn ctx_u_030_a_file_that_was_not_there_is_not_named() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.ask("Sum up the letters");
    let results = [
        ("letters/3.txt", "third-letter"),
        ("letters/9.txt", NO_FILE),
    ];
    journal.calls("read_file", &results);
    journal.fails("http 400", Some("refused"));
    journal.leave_out(&[(from, journal.last())]);
    journal.ask("Sum up the letters");
    let messages = journal.messages()?;
    let line = format!("{SEAM} Don't read again unless the person asks for it: \"letters/3.txt\".");
    assert_eq!(seams(&messages), [line.as_str()]);
    Ok(())
}

// TEST: CTX-U-030
#[test]
fn ctx_u_030_without_a_refusal_of_the_content_no_file_is_named() -> TestResult {
    for (why, reason, failure) in [
        ("the provider was away", "http 503", Some("passing")),
        ("the key was wrong", "http 401", Some("action_needed")),
        (
            "written before the runtime said which it was",
            "http 400",
            None,
        ),
    ] {
        let messages = letters(&[read_of("letters/3.txt")], reason, failure)?;
        assert_eq!(seams(&messages), [SEAM], "{why}");
    }
    Ok(())
}

// TEST: CTX-U-030
#[test]
fn ctx_u_030_with_nothing_left_out_there_is_no_line() -> TestResult {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.turn("two");
    let mut never = journal.clone();
    let through = journal.last();
    // Pressed on the wrong turn, and brought back at once.
    journal.leave_out(&[(from, through)]);
    let mut out = journal.clone();
    out.ask("three");
    assert_eq!(seams(&out.messages()?), [SEAM]);
    journal.leave_out(&[]);
    journal.ask("three");
    never.ask("three");
    assert_eq!(journal.messages()?, never.messages()?);
    Ok(())
}
