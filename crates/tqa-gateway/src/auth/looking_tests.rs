//! GW-U-322: the register of open lines, without a database: what an answer means, and whose lines it ends.
use super::{Asked, Credential, Found, LOOK, Line, Looking, Standing, every, extension};
use crate::auth::Role;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

fn sign_in() -> (Uuid, Credential) {
    let id = Uuid::now_v7();
    (id, Credential::SignIn(id))
}

/// Asked about while no Desktop is held with it.
fn asked(credential: Credential) -> Asked {
    Asked {
        credential,
        held: None,
    }
}

/// Whether the line's right to look has ended.
async fn over(line: &Line) -> bool {
    tokio::time::timeout(Duration::ZERO, line.over())
        .await
        .is_ok()
}

// TEST: GW-U-322
#[tokio::test]
async fn gw_u_322_an_answer_without_it_ends_every_line_of_a_credential_for_good() {
    let looking = Arc::new(Looking::default());
    let ((gone, theirs), (kept, others)) = (sign_in(), sign_in());
    let tabs = [
        looking.open(theirs, Role::Member),
        looking.open(theirs, Role::Member),
    ];
    let other = looking.open(others, Role::Member);
    let asked = [asked(theirs), asked(others)];
    looking.judge(
        &asked,
        &Found::from([(gone, (true, false)), (kept, (true, false))]),
    );
    assert!(!over(&tabs[0]).await && !over(&tabs[1]).await);
    looking.judge(&asked, &Found::from([(kept, (true, false))]));
    assert!(over(&tabs[0]).await && over(&tabs[1]).await);
    assert!(!over(&other).await, "somebody else's");
    // An answer from before doesn't bring it back.
    looking.judge(
        &asked,
        &Found::from([(gone, (true, false)), (kept, (true, false))]),
    );
    assert!(over(&tabs[0]).await);
    assert_eq!(*tabs[0].standing.borrow(), Standing::Taken);
}

// TEST: GW-U-322
#[tokio::test]
async fn gw_u_322_a_line_opened_since_the_question_isnt_judged_by_its_answer() {
    let looking = Arc::new(Looking::default());
    let (_, new) = sign_in();
    let line = looking.open(new, Role::Member);
    looking.judge(&[], &Found::new());
    assert!(!over(&line).await);
}

// TEST: GW-U-322
#[tokio::test]
async fn gw_u_322_the_entry_goes_with_the_last_of_its_lines() {
    let looking = Arc::new(Looking::default());
    let (_, theirs) = sign_in();
    let (first, second) = (
        looking.open(theirs, Role::Member),
        looking.open(theirs, Role::Member),
    );
    drop(first);
    assert!(!looking.entries().is_empty());
    looking.judge(&[asked(theirs)], &Found::new());
    assert!(over(&second).await, "the other tab still ends");
    drop(second);
    assert!(looking.entries().is_empty());
}

// TEST: GW-U-322
#[tokio::test]
async fn gw_u_322_a_role_that_changes_is_told_and_ends_nothing() {
    let looking = Arc::new(Looking::default());
    let (id, theirs) = sign_in();
    let line = looking.open(theirs, Role::Admin);
    assert!(line.admin());
    looking.judge(&[asked(theirs)], &Found::from([(id, (true, false))]));
    let told = tokio::time::timeout(Duration::ZERO, line.role_changed(true)).await;
    assert!(told.is_ok() && !line.admin() && !over(&line).await);
}

// TEST: GW-U-322
#[tokio::test]
async fn gw_u_322_time_that_ran_out_ends_a_line_and_can_be_extended() {
    let looking = Arc::new(Looking::default());
    let (id, theirs) = sign_in();
    let line = looking.open(theirs, Role::Member);
    looking.judge(&[asked(theirs)], &Found::from([(id, (false, false))]));
    assert!(over(&line).await);
    assert_eq!(*line.standing.borrow(), Standing::TimedOut);
    // A request that was let in since shows that it stands again.
    let again = looking.open(theirs, Role::Member);
    assert!(!over(&again).await);
}

// TEST: GW-U-322
#[tokio::test]
async fn gw_u_322_time_ends_no_held_screen_and_a_right_taken_away_does() {
    let looking = Arc::new(Looking::default());
    let token = Uuid::now_v7();
    let line = looking.open(Credential::Token(token), Role::Member);
    let hold = line.hold();
    // A token is asked about as ever: it isn't extended.
    let asked = looking.asked();
    assert!(asked.len() == 1 && asked[0].held.is_none());
    looking.judge(&asked, &Found::from([(token, (false, false))]));
    assert!(line.is_over(false) && !line.is_over(true));
    looking.judge(&asked, &Found::new());
    assert!(line.is_over(true));
    drop(hold);
}

// TEST: GW-U-322
/// What is asked about a held sign-in: since when it has been held without a break, by however many windows.
#[tokio::test(start_paused = true)]
async fn gw_u_322_a_sign_in_is_held_from_the_first_take_over_to_the_last_hand_back() {
    let looking = Arc::new(Looking::default());
    let (id, theirs) = sign_in();
    let line = looking.open(theirs, Role::Member);
    let held = || looking.asked()[0].held;
    assert_eq!(held(), None);
    let first = line.hold();
    tokio::time::advance(Duration::from_mins(5)).await;
    let second = line.hold();
    drop(first);
    assert_eq!(held(), Some(Duration::from_mins(5)));
    // Extended first and still past its time: it had ended before the Take over, which is none.
    let asked = looking.asked();
    looking.judge(&asked, &Found::from([(id, (false, false))]));
    assert!(line.is_over(true));
    drop(second);
    assert_eq!(held(), None);
}

// TEST: GW-U-322
/// The page that held goes, a new one takes over with the same sign-in, and only then does the first hold end: the new
/// one is still held.
#[tokio::test]
async fn gw_u_322_a_hold_that_ends_late_takes_nothing_from_the_next_one() {
    let looking = Arc::new(Looking::default());
    let (_, theirs) = sign_in();
    let held = || {
        looking
            .asked()
            .first()
            .is_some_and(|one| one.held.is_some())
    };
    let page = looking.open(theirs, Role::Member);
    let late = page.hold();
    drop(page);
    assert!(held(), "still looked after without its page");
    let next = looking.open(theirs, Role::Member);
    let taken_over = next.hold();
    drop(late);
    assert!(held(), "the next Take over is extended");
    drop(taken_over);
    assert!(!held());
    drop(next);
    assert!(looking.entries().is_empty(), "nothing is left behind");
}

// TEST: GW-U-322
/// What the gateway itself ended is looked at without waiting for the next turn; otherwise a turn takes its time.
#[tokio::test(start_paused = true)]
async fn gw_u_322_a_look_asked_for_doesnt_wait_for_its_turn() {
    let looking = Arc::new(Looking::default());
    let (_, theirs) = sign_in();
    let _line = looking.open(theirs, Role::Member);
    let took = async || {
        let before = tokio::time::Instant::now();
        looking.due().await;
        before.elapsed()
    };
    assert_eq!(took().await, LOOK);
    looking.look_now();
    assert_eq!(took().await, Duration::ZERO);
    assert_eq!(took().await, LOOK, "asked for once, looked once");
}

// TEST: GW-U-316
#[test]
fn gw_u_316_a_held_sign_in_is_extended_by_what_the_administrator_allows() {
    let (seconds, minutes, hours) = (
        Duration::from_secs,
        Duration::from_mins,
        Duration::from_hours,
    );
    for (session_ttl, by, again) in [
        (seconds(60), seconds(60), seconds(20)),
        (minutes(15), minutes(15), minutes(5)),
        (minutes(70), minutes(70), minutes(10)),
        (hours(24), minutes(70), minutes(10)),
        (hours(24 * 31), minutes(70), minutes(10)),
    ] {
        assert_eq!(extension(session_ttl), by, "{session_ttl:?}");
        assert_eq!(every(session_ttl), again, "{session_ttl:?}");
        assert!(again > LOOK * 2, "looked at in time: {session_ttl:?}");
    }
}
