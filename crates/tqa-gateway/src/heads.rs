//! What stands before a long task's last summary, kept beside the task, so that its runtime loads the task from there on
//! (GW-I-645). One worker makes it after the events are stored: reading a run or several under the task's lock would hold up
//! every event of a working task. So a head may be late, which only costs reading what came since; it may never be wrong,
//! and the runtime holds it against what follows. The rule is the runtime's own ([`tqa_context::from_summary_with`]).
//!
//! No pass over the tasks of before: one gets its head when its runtime asks for it, or with its next summary.
use crate::{GatewayError, app::State};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex, PoisonError},
};
use tokio::sync::Notify;
use tqa_types::{Event, HISTORY_HEAD_FORM, HistoryHead, LeftOutPart, Seq, ServerFrame};
use uuid::Uuid;

/// A head so many events behind is made anew when its task's runtime asks. A start value, to be measured.
const BEHIND: i64 = 10_000;
/// What the worker reads at once.
const PAGE: (u32, u32) = (500, 1024 * 1024);
/// The most the worker holds of one task, in bytes as they were read. A task over it, whose one run is that long, keeps the head it
/// has.
const HELD: usize = 64 * 1024 * 1024;
/// The most tasks that wait; one over it is asked for again by its next summary or start.
const WAITING: usize = 10_000;

/// The head's own time: nobody reads it.
const HEAD_TIME: &str = "2000-01-01T00:00:00Z";

/// The tasks whose head is to be made anew, each once.
#[derive(Default)]
pub(crate) struct Asked {
    tasks: Mutex<(VecDeque<Uuid>, HashSet<Uuid>)>,
    more: Notify,
    #[cfg(feature = "testing")]
    by_hand: std::sync::atomic::AtomicBool,
}

impl Asked {
    pub(crate) fn ask(&self, task: Uuid) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        if tasks.0.len() < WAITING && tasks.1.insert(task) {
            tasks.0.push_back(task);
            self.more.notify_one();
        }
    }
    /// The worker makes no more by itself.
    #[cfg(feature = "testing")]
    pub(crate) fn by_hand(&self) {
        self.by_hand
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    /// The worker's next task.
    fn turn(&self) -> Option<Uuid> {
        #[cfg(feature = "testing")]
        if self.by_hand.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        self.next()
    }
    fn next(&self) -> Option<Uuid> {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        let task = tasks.0.pop_front()?;
        // Asked for again from here on, it is made once more: what comes now may not be read.
        tasks.1.remove(&task);
        Some(task)
    }
}

/// Starts the worker.
pub(crate) fn start(state: &Arc<State>) {
    let owned = state.clone();
    state.tasks.spawn(async move {
        while !owned.cancel.is_cancelled() {
            if let Some(task) = owned.events.heads().turn() {
                made_or_said(&owned, task).await;
                continue;
            }
            tokio::select! {
                () = owned.cancel.cancelled() => {}
                () = owned.events.heads().more.notified() => {}
            }
        }
    });
}

async fn made_or_said(state: &State, task: Uuid) {
    if let Err(error) = Box::pin(make(state, task)).await {
        tracing::debug!(conversation_id = %task, code = error.code(), "a task's head wasn't made; it loads as before");
    }
}

/// Makes every head that was asked for so far.
#[cfg(feature = "testing")]
pub(crate) async fn make_all(state: &State) -> Result<(), GatewayError> {
    while let Some(task) = state.events.heads().next() {
        make(state, task).await?;
    }
    Ok(())
}

/// The task's head for its runtime, when there is one of today's form. None, or one far behind, is made for the next time.
///
/// # Errors
/// Storage failure.
pub(crate) async fn given(state: &State, task: Uuid) -> Result<Option<HistoryHead>, GatewayError> {
    let kept = kept(state, task).await?;
    let last = last(state, task).await?;
    let read = kept.as_ref().map_or(Seq::ZERO, |(_, through)| *through);
    if crate::wire::db_sequence(last)?.saturating_sub(crate::wire::db_sequence(read)?) > BEHIND {
        state.events.heads().ask(task);
    }
    // Never one that begins behind what is stored, as after a restore of the database that lost events.
    Ok(kept.map(|(head, _)| head).filter(|head| head.begin <= last))
}

async fn last(state: &State, task: Uuid) -> Result<Seq, GatewayError> {
    let id = task
        .to_string()
        .parse()
        .map_err(|_| GatewayError::StoreUnavailable)?;
    state.events.watermark(&id).await
}

/// The stored head, and the last event read for it.
async fn kept(state: &State, task: Uuid) -> Result<Option<(HistoryHead, Seq)>, GatewayError> {
    let form = i32::try_from(HISTORY_HEAD_FORM).map_err(|_| GatewayError::StoreUnavailable)?;
    let row = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query!(
            "SELECT head, through FROM task_heads WHERE conversation_id = $1 AND form = $2",
            task,
            form
        )
        .fetch_optional(&state.pool)
        .await?)
    })
    .await?;
    let Some(row) = row else { return Ok(None) };
    let through = crate::wire::from_db_sequence(row.through)?;
    // One that can't be read is none: the task loads as before, and the next one takes its place.
    let head = serde_json::from_slice(&row.head).ok();
    Ok(head.map(|head| (head, through)))
}

/// Makes the task's head anew from the last one, or from the task's first event, and keeps it.
///
/// # Errors
/// Storage failure, or a journal that is no history.
pub(crate) async fn make(state: &State, task: Uuid) -> Result<(), GatewayError> {
    let choices = state.events.choices(task).await?;
    let choices: Arc<Vec<Vec<LeftOutPart>>> =
        Arc::new(choices.into_iter().map(|(_, parts)| parts).collect());
    let stored = kept(state, task).await?;
    let through = stored.as_ref().map(|(_, through)| *through);
    let kept = stored.map(|(head, _)| head);
    // One made for another choice is no beginning any more: then from the first event.
    let mut read_as = read(state, task, &choices, kept.clone()).await?;
    if kept.is_some() && matches!(read_as, Read::NoHead) {
        read_as = read(state, task, &choices, None).await?;
    }
    let (head, through) = match (read_as, through) {
        (Read::Head(head, through), _) => (head, through),
        // Not from the first event either: no summary stands, and what is kept would be read at each start for nothing.
        (Read::NoHead, Some(through)) => return forget(state, task, through).await,
        _ => return Ok(()),
    };
    let form = i32::try_from(HISTORY_HEAD_FORM).map_err(|_| GatewayError::StoreUnavailable)?;
    let begin = crate::wire::db_sequence(head.begin)?;
    let through = crate::wire::db_sequence(through)?;
    let head = serde_json::to_vec(&head).map_err(|_| GatewayError::StoreUnavailable)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        // The task may be gone meanwhile; and a worker of another gateway may have read further.
        sqlx::query!(
            "INSERT INTO task_heads AS kept (conversation_id, form, begin_seq, through, head) \
             SELECT id, $2, $3, $4, $5 FROM conversations WHERE id = $1 AND state = 'active' \
             ON CONFLICT (conversation_id) DO UPDATE SET form = excluded.form, begin_seq = excluded.begin_seq, \
             through = excluded.through, head = excluded.head, made_at = CURRENT_TIMESTAMP \
             WHERE kept.form <> excluded.form OR kept.through < excluded.through",
            task,
            form,
            begin,
            through,
            head
        )
        .execute(&state.pool)
        .await?;
        Ok(())
    })
    .await
}

/// Takes away the task's head that was read through `through` and fits no choice any more; never one that was made since
/// (GW-I-741).
async fn forget(state: &State, task: Uuid, through: Seq) -> Result<(), GatewayError> {
    let through = crate::wire::db_sequence(through)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "DELETE FROM task_heads WHERE conversation_id = $1 AND through = $2",
            task,
            through
        )
        .execute(&state.pool)
        .await?;
        Ok(())
    })
    .await
}

/// What reading a task ends with.
enum Read {
    /// Its head, and the last event read for it.
    Head(Box<HistoryHead>, Seq),
    /// Nothing is to be left out, or the head it was read from doesn't fit the choices.
    NoHead,
    /// One run is too long to hold.
    TooMuch,
}

/// Reads the task from `head` on, or from its first event, and cuts it at each summary, as a runtime's memory does.
async fn read(
    state: &State,
    task: Uuid,
    choices: &Arc<Vec<Vec<LeftOutPart>>>,
    head: Option<HistoryHead>,
) -> Result<Read, GatewayError> {
    let id = task
        .to_string()
        .parse()
        .map_err(|_| GatewayError::StoreUnavailable)?;
    let mut after = head
        .as_ref()
        .map_or(Seq::ZERO, |head| head.begin.previous().unwrap_or(Seq::ZERO));
    let mut frames: Vec<ServerFrame> = Vec::new();
    frames.extend(head.map(|head| framed(after, head)));
    let mut size = 0_usize;
    loop {
        let page = state.events.read_sized(&id, after, PAGE).await?;
        let Some(last) = page.last().and_then(crate::wire::sequence) else {
            break;
        };
        after = last;
        let cut = page.iter().any(|frame| {
            matches!(
                frame,
                ServerFrame::Event {
                    event: Event::Compaction { .. },
                    ..
                }
            )
        });
        size += page.iter().map(sized).sum::<usize>();
        frames.extend(page.into_iter().map(kept_frame));
        if cut {
            frames = cut_here(frames, choices).await?;
            size = frames.iter().map(sized).sum();
        }
        if size > HELD {
            tracing::debug!(conversation_id = %task, "a task's head wasn't made: one run is too long to hold");
            return Ok(Read::TooMuch);
        }
    }
    let frames = cut_here(frames, choices).await?;
    let standing = tqa_context::standing(&frames, Some(choices))
        .map_err(|_| GatewayError::StoreUnavailable)?;
    if !matches!(standing, tqa_context::Standing::Whole(_)) {
        return Ok(Read::NoHead);
    }
    Ok(frames
        .into_iter()
        .next()
        .map_or(Read::NoHead, |frame| match frame {
            ServerFrame::Event {
                event: Event::HistoryHead(head),
                ..
            } => Read::Head(head, after),
            _ => Read::NoHead,
        }))
}

/// Off the threads that answer requests: a long run takes a while to read.
async fn cut_here(
    held: Vec<ServerFrame>,
    choices: &Arc<Vec<Vec<LeftOutPart>>>,
) -> Result<Vec<ServerFrame>, GatewayError> {
    let choices = choices.clone();
    tokio::task::spawn_blocking(move || {
        tqa_context::from_summary_with(&held, Some(&choices)).unwrap_or(held)
    })
    .await
    .map_err(|_| GatewayError::Cancelled)
}

/// The head as the first event of the list that follows it.
fn framed(seq: Seq, head: HistoryHead) -> ServerFrame {
    ServerFrame::Event {
        seq,
        run_id: None,
        step: None,
        ts: HEAD_TIME.into(),
        event: Event::HistoryHead(Box::new(head)),
    }
}

/// The frame as a runtime's memory keeps it, without the text of a tool's output.
fn kept_frame(frame: ServerFrame) -> ServerFrame {
    match frame {
        ServerFrame::Event {
            seq,
            run_id,
            step,
            ts,
            event,
        } => ServerFrame::Event {
            seq,
            run_id,
            step,
            ts,
            event: tqa_context::kept(event),
        },
        frame => frame,
    }
}

/// About how much of the memory the frame takes: a head and a part that is put away are small and have no such form.
fn sized(frame: &ServerFrame) -> usize {
    serde_json::to_vec(frame).map_or(0, |bytes| bytes.len())
}
