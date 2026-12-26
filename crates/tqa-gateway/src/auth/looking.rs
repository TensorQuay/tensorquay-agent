//! Who may still look (GW-I-460): the register of every line a page holds open, and the one question about all of them.
//! A line (a task's or a channel's event stream, a Desktop's screen, a preview's link) is asked who opened it once, at
//! its opening; without this it went on for as long as it liked after the right to it had ended.
//!
//! There is one entry for each sign-in or API token with a line open, however many it has. Every few seconds, and at once
//! when the gateway itself ends one, one query asks which of them still stand; nothing is asked while nothing is open.
//! Two kinds of end are told apart: a right that was **taken away** (signed out, the password changed or reset, the token
//! revoked, the person switched off), which is final, and **time** that ran out.
//!
//! Time never ends a Desktop its person holds (ADR-0039 section 6: only the person ends a Take over). While they do, their
//! sign-in is extended, never by more than the administrator lets one last, and about an hour is left after the hand-back
//! (GW-I-607). One that was taken away is never brought back. A token isn't extended, as its owner chose its last day.
//!
//! Only an answer without the entry means that it is gone. A database that doesn't answer says nothing about anyone, so
//! an outage ends no page, however long it lasts.
use super::Role;
use crate::{GatewayError, app::State};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    time::Instant,
};
use uuid::Uuid;

/// How often the open lines are looked at. What the gateway doesn't hear of, a reset on the host or time, ends within it.
const LOOK: Duration = Duration::from_secs(3);
/// How long a look waits for its answer, a free connection included.
const ANSWER: Duration = Duration::from_secs(3);
/// How long before its Take over a sign-in may have run out and still be extended: the press takes a moment to arrive.
const BEFORE: Duration = Duration::from_secs(10);

/// How long an extended sign-in lasts from then: never longer than the administrator lets one last.
fn extension(session_ttl: Duration) -> Duration {
    session_ttl.min(Duration::from_mins(70))
}

/// How long until it is extended again.
fn every(session_ttl: Duration) -> Duration {
    (session_ttl / 3).min(Duration::from_mins(10))
}

/// What a request signed in with: a stored sign-in, or a personal API token.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Credential {
    SignIn(Uuid),
    Token(Uuid),
}

/// What the last answer said about a credential.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Standing {
    /// It stands, for an administrator or another person.
    Stands { admin: bool },
    /// It is there, past its time.
    TimedOut,
    /// It was taken away. Final: it never stands again.
    Taken,
}

impl Standing {
    /// Whether a line ends for it, one whose person `holds` a Desktop over it or not.
    fn is_over(self, holds: bool) -> bool {
        match self {
            Self::Stands { .. } => false,
            Self::TimedOut => !holds,
            Self::Taken => true,
        }
    }

    /// Turns to `next`, and says whether that changed anything. What was taken away stays so.
    fn turn(&mut self, next: Self) -> bool {
        let changed = *self != next && *self != Self::Taken;
        if changed {
            *self = next;
        }
        changed
    }
}

/// One credential with lines open.
struct Entry {
    lines: usize,
    /// How many Desktops its person holds with it now, and since when without a break.
    held: Option<(usize, Instant)>,
    standing: watch::Sender<Standing>,
}

/// A credential to look at, and for how long a Desktop has been held with it, if that is a sign-in: one to extend.
#[derive(Clone, Copy)]
struct Asked {
    credential: Credential,
    held: Option<Duration>,
}

/// The credentials found by a look: by id, whether each is within its time, and whether its person is an administrator.
type Found = HashMap<Uuid, (bool, bool)>;

/// Every line open now, by the credential that opened it.
#[derive(Default)]
pub(crate) struct Looking {
    open: Mutex<HashMap<Credential, Entry>>,
    /// The first line was opened.
    begun: Notify,
    /// The gateway ended a credential itself: look now.
    now: Notify,
    /// How many looks have begun, and which of them was the last to end.
    looks: watch::Sender<(u64, u64)>,
}

impl Looking {
    fn entries(&self) -> MutexGuard<'_, HashMap<Credential, Entry>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes one more line of `credential`, just found to stand for a person with `role`. Taken before the line's first
    /// byte: an end that comes between the request's check and this is found by the next look.
    pub(crate) fn open(self: &Arc<Self>, credential: Credential, role: Role) -> Line {
        let stands = Standing::Stands {
            admin: role == Role::Admin,
        };
        let mut entries = self.entries();
        if entries.is_empty() {
            self.begun.notify_one();
        }
        let entry = entries.entry(credential).or_insert_with(|| Entry {
            lines: 0,
            held: None,
            standing: watch::channel(stands).0,
        });
        entry.lines += 1;
        // It was past its time and stands again (its person holds a Desktop with it): this request has just shown that.
        entry.standing.send_if_modified(|now| {
            let again = *now == Standing::TimedOut;
            if again {
                *now = stands;
            }
            again
        });
        let standing = entry.standing.subscribe();
        drop(entries);
        Line {
            looking: self.clone(),
            credential,
            standing,
        }
    }

    /// Looks now, not only at the next turn: the gateway has just ended a sign-in or a token, or changed a role.
    pub(crate) fn look_now(&self) {
        self.now.notify_one();
    }

    /// Ends when the next look is due; not while nothing is open.
    async fn due(&self) {
        if self.entries().is_empty() {
            self.begun.notified().await;
        }
        tokio::select! {
            () = tokio::time::sleep(LOOK) => {}
            () = self.now.notified() => {}
        }
    }

    /// Tells the lines of each credential in `asked` what `found` says about it. One that was opened since the question
    /// isn't in `asked`, so it isn't judged by an answer from before it. A held sign-in was to be extended first: one
    /// still past its time had ended before its Take over, which is none then.
    fn judge(&self, asked: &[Asked], found: &Found) {
        let entries = self.entries();
        for Asked { credential, held } in asked {
            let Some(entry) = entries.get(credential) else {
                continue;
            };
            let (Credential::SignIn(id) | Credential::Token(id)) = credential;
            let next = match found.get(id) {
                None => Standing::Taken,
                Some((false, _)) if held.is_some() => Standing::Taken,
                Some((false, _)) => Standing::TimedOut,
                Some((true, admin)) => Standing::Stands { admin: *admin },
            };
            entry.standing.send_if_modified(|now| now.turn(next));
        }
    }
}

/// For the unit tests of what is in the register.
#[cfg(test)]
impl Looking {
    pub(crate) fn taken_for_test(&self, credential: Credential) {
        let held = None;
        self.judge(&[Asked { credential, held }], &Found::new());
    }

    pub(crate) fn is_open_for_test(&self) -> bool {
        !self.entries().is_empty()
    }
}

/// One open line's place in the register. Dropped, it goes, and with a credential's last one its entry.
pub(crate) struct Line {
    looking: Arc<Looking>,
    credential: Credential,
    standing: watch::Receiver<Standing>,
}

impl Line {
    /// Ends once the right to look has: taken away, or past its time.
    pub(crate) async fn over(&self) {
        self.over_holding(false).await;
    }

    /// [`Self::over`] for a screen, whose person `holds` the Desktop or not: time never ends a held one.
    pub(crate) async fn over_holding(&self, holds: bool) {
        let mut standing = self.standing.clone();
        // The register holds the other end for as long as this line is in it.
        let _ = standing.wait_for(|now| now.is_over(holds)).await;
    }

    /// Whether [`Self::over_holding`] has ended.
    pub(crate) fn is_over(&self, holds: bool) -> bool {
        self.standing.borrow().is_over(holds)
    }

    /// Whether the right to look has ended by now, by an answer to a question from after this call; no answer says no.
    /// For a screen about to open, and for one that ends for another reason, before its page is told which.
    pub(crate) async fn ended_by_now(&self) -> bool {
        if self.is_over(false) {
            return true;
        }
        let mut looks = self.looking.looks.subscribe();
        let next = looks.borrow().0 + 1;
        self.looking.look_now();
        // One may be under way, begun before this: its answer isn't the one, so there may be two to wait for.
        let answered = looks.wait_for(|(_, ended)| *ended >= next);
        let _ = tokio::time::timeout(ANSWER * 2, answered).await;
        self.is_over(false)
    }

    /// The person takes a Desktop over: until the hold is dropped, their sign-in doesn't run out.
    pub(crate) fn hold(&self) -> Hold {
        // The entry is there: this line is in it.
        if let Some(entry) = self.looking.entries().get_mut(&self.credential) {
            entry.lines += 1;
            let (count, since) = entry.held.unwrap_or_else(|| (0, Instant::now()));
            entry.held = Some((count + 1, since));
        }
        self.looking.look_now();
        Hold(Self {
            looking: self.looking.clone(),
            credential: self.credential,
            standing: self.standing.clone(),
        })
    }

    /// Whether the person is an administrator, as last answered.
    pub(crate) fn admin(&self) -> bool {
        matches!(*self.standing.borrow(), Standing::Stands { admin: true })
    }

    /// Ends once the person is an administrator where they weren't (`was`), or no more where they were.
    pub(crate) async fn role_changed(&self, was: bool) {
        let mut standing = self.standing.clone();
        let _ = standing
            .wait_for(|now| *now == Standing::Stands { admin: !was })
            .await;
    }
}

/// A Desktop held with a credential, from the Take over to its end, whatever ends it. It has a line of its own, so the
/// entry it counts in can't go while it lives: without one, a hold that outlived its page's line would have counted down
/// the next page's Take over, whose sign-in was then extended no more.
pub(crate) struct Hold(Line);

impl Drop for Hold {
    fn drop(&mut self) {
        let line = &self.0;
        if let Some(entry) = line.looking.entries().get_mut(&line.credential) {
            entry.held = entry
                .held
                .filter(|(count, _)| *count > 1)
                .map(|(count, since)| (count - 1, since));
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let mut entries = self.looking.entries();
        if let Some(entry) = entries.get_mut(&self.credential) {
            entry.lines -= 1;
            if entry.lines == 0 {
                entries.remove(&self.credential);
            }
        }
    }
}

impl Looking {
    /// Everything open now, to be asked about.
    fn asked(&self) -> Vec<Asked> {
        self.entries()
            .iter()
            .map(|(credential, entry)| Asked {
                credential: *credential,
                held: match credential {
                    Credential::SignIn(_) => entry.held.map(|(_, since)| since.elapsed()),
                    Credential::Token(_) => None,
                },
            })
            .collect()
    }
}

/// One question about every credential with a line open, once the held sign-ins that run low have been extended.
///
/// # Errors
/// The store didn't answer in time: nobody is judged.
async fn look(state: &State) -> Result<(), GatewayError> {
    let asked = state.looking.asked();
    if asked.is_empty() {
        return Ok(());
    }
    state.looking.looks.send_modify(|(begun, _)| *begun += 1);
    let found = crate::io::bounded(ANSWER, &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        extend(state, &mut connection, &asked).await?;
        find(&mut connection, &asked).await
    })
    .await
    .map_err(|error| match error {
        GatewayError::Timeout => GatewayError::StoreUnavailable,
        other => other,
    });
    if let Ok(found) = &found {
        state.looking.judge(&asked, found);
    }
    state
        .looking
        .looks
        .send_modify(|(begun, ended)| *ended = *begun);
    found.map(|_| ())
}

/// Extends each sign-in a Desktop is held with, once less than an hour or two thirds of `session_ttl` is left. Its own
/// time doesn't count since the Take over, so one that ran out while the database was away goes on.
async fn extend(
    state: &State,
    connection: &mut sqlx::PgConnection,
    asked: &[Asked],
) -> Result<(), GatewayError> {
    let seconds = |time: Duration| i64::try_from(time.as_secs()).unwrap_or(i64::MAX);
    let (mut ids, mut held) = (Vec::new(), Vec::new());
    for one in asked {
        if let (Credential::SignIn(id), Some(so_far)) = (one.credential, one.held) {
            ids.push(id);
            held.push(seconds(so_far + BEFORE));
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    let session_ttl = state.config.session_ttl;
    let extension = extension(session_ttl);
    // Before it is due rather than after: what is left never falls below what was promised.
    let low = (extension + LOOK * 2).saturating_sub(every(session_ttl));
    sqlx::query!(
        "UPDATE sessions s SET expires_at = CURRENT_TIMESTAMP + $3::bigint * INTERVAL '1 second', updated_at = CURRENT_TIMESTAMP FROM unnest($1::uuid[], $2::bigint[]) AS held(id, seconds), users u WHERE s.id = held.id AND u.id = s.user_id AND u.disabled_at IS NULL AND s.expires_at > CURRENT_TIMESTAMP - held.seconds * INTERVAL '1 second' AND s.expires_at < CURRENT_TIMESTAMP + $4::bigint * INTERVAL '1 second'",
        &ids,
        &held,
        seconds(extension),
        seconds(low)
    )
    .execute(connection)
    .await?;
    Ok(())
}

/// Which of the credentials are still there, not revoked and their person not switched off.
async fn find(connection: &mut sqlx::PgConnection, asked: &[Asked]) -> Result<Found, GatewayError> {
    let (mut sign_ins, mut tokens) = (Vec::new(), Vec::new());
    for one in asked {
        match one.credential {
            Credential::SignIn(id) => sign_ins.push(id),
            Credential::Token(id) => tokens.push(id),
        }
    }
    let rows = sqlx::query!(
        "SELECT s.id AS \"id!\", s.expires_at > CURRENT_TIMESTAMP AS \"in_time!\", u.role = 'admin' AS \"admin!\" FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = ANY($1) AND u.disabled_at IS NULL UNION ALL SELECT t.id, t.expires_at > CURRENT_TIMESTAMP, u.role = 'admin' FROM api_tokens t JOIN users u ON u.id = t.user_id WHERE t.id = ANY($2) AND t.revoked_at IS NULL AND u.disabled_at IS NULL",
        &sign_ins,
        &tokens
    )
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.id, (row.in_time, row.admin)))
        .collect())
}

/// Starts looking at the open lines.
pub(crate) fn start(state: &Arc<State>) {
    let owned = state.clone();
    state.tasks.spawn(async move {
        let mut quiet = crate::sweep_quiet::Quiet::new("the look at the open pages");
        loop {
            tokio::select! {
                biased;
                () = owned.cancel.cancelled() => break,
                () = owned.looking.due() => {}
            }
            // A preview nobody loads from any more isn't open: nothing is asked for its sake.
            owned.site_passes.sweep(std::time::Instant::now());
            let outcome = look(&owned).await;
            if !owned.cancel.is_cancelled() {
                quiet.note(&outcome, Instant::now());
            }
        }
    });
}

#[cfg(feature = "testing")]
impl Looking {
    /// How many looks have begun, for [`crate::Gateway::looks_for_test`].
    pub(crate) fn begun_for_test(&self) -> u64 {
        self.looks.borrow().0
    }
}

#[cfg(test)]
#[path = "looking_tests.rs"]
mod tests;
