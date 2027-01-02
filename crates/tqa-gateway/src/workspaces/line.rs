//! The line in which copies of workspaces go (GW-I-667): one at a time for each person, at most four in the whole server,
//! in the order they were asked for. Side by side they are no faster on one disk, and each holds its unflushed step in
//! memory. A copy waits for its person's turn first, then for one of the server's places, so one person's copies that wait
//! never hold a place.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, PoisonError},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

/// The copies that go at once in the whole server.
const PLACES: usize = 4;

/// The server's line of copies.
pub(crate) struct Line {
    places: Arc<Semaphore>,
    people: Mutex<HashMap<Uuid, Arc<Semaphore>>>,
    making: Arc<Mutex<HashSet<Uuid>>>,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            places: Arc::new(Semaphore::new(PLACES)),
            people: Mutex::default(),
            making: Arc::default(),
        }
    }
}

/// A copy's place; dropped, the next one goes.
pub(super) struct Place {
    _person: OwnedSemaphorePermit,
    _server: OwnedSemaphorePermit,
}

/// A copy this server has taken on; dropped, it is over.
pub(super) struct Making {
    all: Arc<Mutex<HashSet<Uuid>>>,
    copy: Uuid,
}

impl Drop for Making {
    fn drop(&mut self) {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(&self.copy);
    }
}

impl Line {
    /// Notes that this server makes `copy`, from the line until its outcome is stored.
    pub(super) fn takes(&self, copy: Uuid) -> Making {
        let mut all = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        all.insert(copy);
        Making {
            all: self.making.clone(),
            copy,
        }
    }

    /// Whether this server makes `copy` or has it in line: a copy stored as being made that it hasn't never ends.
    pub(crate) fn makes(&self, copy: Uuid) -> bool {
        let all = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        all.contains(&copy)
    }

    /// Resolves to a place for a copy of `person`'s; `None` never comes, as the line isn't closed. Its place in the order is
    /// the moment the future is first polled.
    pub(super) fn place(&self, person: Uuid) -> impl Future<Output = Option<Place>> + Send + use<> {
        let own = {
            let mut people = self.people.lock().unwrap_or_else(PoisonError::into_inner);
            // Only the map holds it: that person has no copy any more.
            people.retain(|_, turn| Arc::strong_count(turn) > 1);
            people
                .entry(person)
                .or_insert_with(|| Arc::new(Semaphore::new(1)))
                .clone()
        };
        let places = self.places.clone();
        async move {
            let person = own.acquire_owned().await.ok()?;
            let server = places.acquire_owned().await.ok()?;
            Some(Place {
                _person: person,
                _server: server,
            })
        }
    }
}

/// Why a copy failed, where whoever waits for it can do something about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Cut {
    /// The server restarted while it waited or was made.
    Restart,
    /// The files are over the copy's quota, or too many or too deep.
    TooLarge,
}

/// What is noted of copies, in memory: it is asked for in the process that learnt it.
pub(super) type Notes<T> = HashMap<Uuid, T>;
/// More copies than this are never noted and unasked in one process's time without the oldest notes being of no use.
const NOTES_KEPT: usize = 1024;

/// Notes `what` of `copy`.
pub(super) fn note<T>(notes: &Mutex<Notes<T>>, copy: Uuid, what: T) {
    let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
    if notes.len() >= NOTES_KEPT {
        notes.clear();
    }
    notes.insert(copy, what);
}

/// What was noted of `copy`, if anything.
pub(super) fn noted<T: Clone>(notes: &Mutex<Notes<T>>, copy: Uuid) -> Option<T> {
    notes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&copy)
        .cloned()
}

/// Why copies failed: asked for at the copy's end, or after the start-up that found it cut.
static CUT: LazyLock<Mutex<Notes<Cut>>> = LazyLock::new(Mutex::default);

/// Notes why `copy` failed.
pub(super) fn note_cut(copy: Uuid, why: Cut) {
    note(&CUT, copy, why);
}

/// Why `copy` failed, if that is known.
pub(crate) fn why_cut(copy: Uuid) -> Option<Cut> {
    noted(&CUT, copy)
}
