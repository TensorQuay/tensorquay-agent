//! CORE-U-105, CORE-E-045: the task's history file tells nothing of a part that its person left out (`history.left_out`,
//! revision 19), and is whole again once the part is back.
#[path = "support/left_out_journal.rs"]
mod left_out_journal;
use left_out_journal::*;
use tqa_context::{plan_compaction, recorded_history};
use tqa_types::{Seq, ServerFrame};

/// The sections of the task's history file as it is made now: where each ends, and its text.
fn history_sections(frames: &[ServerFrame]) -> Fallible<Vec<(Seq, String)>> {
    let file = recorded_history(frames)?;
    let sections = file.split("\n<!-- through_seq ").skip(1).map(|section| {
        let (through, rest) = section.split_once(" -->\n").ok_or("no end")?;
        let (_, text) = rest.split_once("\n\n").ok_or("no text")?;
        Ok((Seq::from(through.parse::<u64>()?), text.to_owned()))
    });
    sections.collect()
}

/// The journal with one summary after the word's turn and one after a later turn, both made from everything; where the
/// word's part begins and ends.
fn twice_summarised() -> (Journal, usize, usize) {
    let mut journal = Journal::default();
    journal.turn("one");
    journal.turn("two");
    let before = journal.last();
    let from = journal.turn(WORD);
    let through = journal.last();
    journal.ask("four");
    journal.summary(before, "the first summary");
    journal.answer("answer to four", "");
    journal.turn("five");
    let end_of_five = journal.last();
    journal.ask("six");
    journal.summary(end_of_five, "the second summary");
    journal.answer("answer to six", "");
    (journal, from, through)
}

// TEST: CORE-U-105
/// The text for the task's history file: one section for each summary that is made from what is in, each as it was
/// written when its summary was made, and nothing for one that tells of the part.
#[test]
fn core_u_105_the_history_file_holds_the_turns_of_the_summaries_that_count() -> TestResult {
    let (mut journal, from, through) = twice_summarised();
    let whole = history_sections(&journal.read_back()?)?;
    assert_eq!(whole.len(), 2);
    assert!(whole[0].1.contains("what two.txt says") && !whole[0].1.contains(WORD));
    assert!(whole[1].1.contains(WORD) && whole[1].1.contains("what five.txt says"));
    assert!(!whole[1].1.contains("what two.txt says"), "said twice");

    journal.leave_out(&[(from, journal.last())]);
    let left = history_sections(&journal.read_back()?)?;
    assert_eq!(left, whole[..1], "the first is made from what is in");
    // The part alone, with the later turns in: the second summary still tells of it.
    let (mut middle, ..) = twice_summarised();
    middle.leave_out(&[(from, through)]);
    assert_eq!(history_sections(&middle.read_back()?)?, whole[..1]);

    journal.leave_out(&[]);
    assert_eq!(history_sections(&journal.read_back()?)?, whole);
    Ok(())
}

// TEST: CORE-U-105
#[test]
fn core_u_105_a_section_is_what_its_summary_replaced() -> TestResult {
    let mut journal = Journal::default();
    for n in 1..=9 {
        journal.turn(&format!("turn-{n}"));
    }
    journal.ask("ten");
    let plan = plan_compaction(&journal.read_back()?)?.ok_or("nothing to summarise")?;
    let through = plan.through_seq.to_string().parse()?;
    journal.summary(through, "the summary");
    assert_eq!(
        history_sections(&journal.read_back()?)?,
        [(plan.through_seq, plan.replaced_text())]
    );
    Ok(())
}

/// A message whose own run was summarised while it went, so that the summary kept it whole beside it, then enough turns for
/// a second summary, made as the loop makes it. Where the message's turn begins and ends, and what the second replaced.
fn kept_beside() -> Fallible<(Journal, usize, usize, (Seq, String))> {
    let mut journal = Journal::default();
    journal.turn("one");
    let from = journal.ask(WORD);
    journal.read("a.txt", "what a.txt says");
    let inside = journal.last();
    journal.read("b.txt", "what b.txt says");
    journal.summary(inside, "the first summary");
    journal.answer("answer to it", "");
    let through = journal.last();
    for n in 3..=9 {
        journal.turn(&format!("turn-{n}"));
    }
    journal.ask("ten");
    let plan = plan_compaction(&journal.read_back()?)?.ok_or("nothing to summarise")?;
    journal.summary(plan.through_seq.to_string().parse()?, "the second summary");
    journal.answer("answer to ten", "");
    let replaced = (plan.through_seq, plan.replaced_text());
    Ok((journal, from, through, replaced))
}

// TEST: CORE-U-105
/// The second summary replaced the message that the first had kept beside it (CTX-U-031): the file that is written again
/// has it in the same place, or going back anywhere in the task would lose it for good.
#[test]
fn core_u_105_the_file_written_again_has_the_message_kept_beside_a_summary() -> TestResult {
    let (mut journal, .., replaced) = kept_beside()?;
    assert!(
        replaced.1.contains(WORD),
        "the second summary didn't take it up"
    );
    let last = journal.turn("eleven");
    journal.leave_out(&[(last, journal.last())]);
    let sections = history_sections(&journal.read_back()?)?;
    assert_eq!(sections.len(), 2);
    assert!(!sections[0].1.contains(WORD), "it stood beside the first");
    assert_eq!(sections[1], replaced);
    Ok(())
}

// TEST: CORE-E-045
/// The file has a message that a summary had kept beside it, but never one that the person left out.
#[test]
fn core_e_045_a_left_out_message_is_not_put_back() -> TestResult {
    let (mut journal, from, through, _) = kept_beside()?;
    let looked_for = |journal: &Journal| -> Fallible<bool> {
        Ok(recorded_history(&journal.read_back()?)?.contains(WORD))
    };
    assert!(looked_for(&journal)?);
    journal.leave_out(&[(from, through)]);
    // The next summary is made without it, and would have it replaced like any other message.
    journal.ask("eleven");
    let plan = plan_compaction(&journal.read_back()?)?.ok_or("nothing to summarise")?;
    assert!(!plan.replaced_text().contains(WORD));
    journal.summary(plan.through_seq.to_string().parse()?, "the third summary");
    journal.answer("answer to eleven", "");
    assert!(!looked_for(&journal)?, "it would go back into the file");
    journal.leave_out(&[]);
    assert!(looked_for(&journal)?, "brought back");
    Ok(())
}
