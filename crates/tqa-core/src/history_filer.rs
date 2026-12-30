//! Makes a task's history file anew from its stored journal, page by page (CORE-E-051): the memory may hold only the end of a long
//! task, and the file has to begin at its first message.
use crate::SinkError;
use async_trait::async_trait;
use std::{
    fs::File,
    io::{BufWriter, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio_util::sync::CancellationToken;
use tqa_context::{Filed, HeldBound, HistoryPages, HistoryPagesError};
use tqa_types::{Event, LeftOutPart, Seq, ServerFrame};

/// A choice of what is left out, and the event that journaled it.
pub type Choice = (Seq, Vec<LeftOutPart>);

/// The task's stored journal, a page at a time.
#[async_trait]
pub trait HistorySource: Send + Sync {
    /// The events right behind `after`, in order; none when there are no more.
    async fn page(&self, after: Seq) -> Result<Vec<ServerFrame>, SinkError>;
    /// Every choice of what is left out up to the event `last`, each with its own event, in order, when whoever keeps the journal
    /// can say; else it is read for them.
    async fn choices(&self, last: Seq) -> Result<Option<Vec<Choice>>, SinkError> {
        let _ = last;
        Ok(None)
    }
}

/// From so many events on, the file is made beside the run: reading them takes seconds, which a person would wait for.
pub const FILED_BESIDE_FROM: u64 = 100_000;

/// What a making may hold at once, as the runtime's own memory may.
pub const FILED_FROM: HeldBound = HeldBound {
    frames: 1_000_000,
    bytes: 256 * 1024 * 1024,
};

/// What became of a file that has to be made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Making {
    /// It is there, complete.
    Done,
    /// It is being made, beside the run.
    Beside,
    /// It couldn't be made now, or last time; the next run tries again. Nothing is said of it.
    Failed,
}

/// Makes one task's history file, never two at once. It lives as long as the task's environment, not as long as a run.
pub struct HistoryFiler {
    source: Arc<dyn HistorySource>,
    beside_from: u64,
    shutdown: CancellationToken,
    beside: Mutex<Option<Beside>>,
    bound: HeldBound,
    /// The choices (or none) for which the journal holds more at once than the bound: that doesn't change, so it isn't read again.
    too_large: Mutex<Vec<Option<Seq>>>,
}

/// A making beside the runs, and what they are told of it.
struct Beside {
    /// Whether it failed by itself: one that was ended for another choice says nothing of the next.
    making: JoinHandle<bool>,
    told: Making,
    /// The choice it is made for, and its end.
    choice: Option<Seq>,
    stop: CancellationToken,
    /// Where it is made.
    staged: PathBuf,
}

/// The file while it is made. It is left behind, empty, by a making that failed or was cut off, and only one that ends well
/// takes it away: whoever begins and finds it promises nothing.
const STAGED: &str = ".history.md.pages";

#[derive(Debug, thiserror::Error)]
enum FilerError {
    #[error("the stored journal can't be read: {0}")]
    Source(#[from] SinkError),
    #[error(transparent)]
    Pages(#[from] HistoryPagesError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("the stored journal ends before the last summary or choice")]
    Behind,
    #[error("the environment ends")]
    Stopped,
}

impl HistoryFiler {
    /// For one task, until `shutdown`; the file of a journal of `beside_from` events or more is made beside the run
    /// ([`FILED_BESIDE_FROM`]).
    #[must_use]
    pub fn new(
        source: Arc<dyn HistorySource>,
        beside_from: u64,
        shutdown: CancellationToken,
    ) -> Arc<Self> {
        Self::bounded(source, beside_from, FILED_FROM, shutdown)
    }

    /// The same, holding at most `bound` of the journal at once: a file that would need more isn't made (CORE-E-070).
    #[must_use]
    pub fn bounded(
        source: Arc<dyn HistorySource>,
        beside_from: u64,
        bound: HeldBound,
        shutdown: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            source,
            beside_from,
            shutdown,
            beside: Mutex::new(None),
            bound,
            too_large: Mutex::new(Vec::new()),
        })
    }

    fn too_large(&self) -> std::sync::MutexGuard<'_, Vec<Option<Seq>>> {
        self.too_large
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the file of a journal with `events` events is made beside the run.
    pub(crate) fn is_long(&self, events: Seq) -> bool {
        events >= Seq::from(self.beside_from)
    }

    /// Makes the file in `directory` anew, complete at least as `wanted` says, from a journal of `events` events.
    pub(crate) async fn make(
        self: &Arc<Self>,
        directory: PathBuf,
        wanted: Filed,
        events: Seq,
    ) -> Making {
        if self.too_large().contains(&wanted.choice) {
            return Making::Failed;
        }
        if self.is_long(events) {
            return self.make_beside(directory, wanted);
        }
        if self.made(&directory, wanted, &self.shutdown).await {
            Making::Done
        } else {
            Making::Failed
        }
    }

    /// Begins the file, unless one is being made. `Beside` only when the last making didn't fail: a run would promise a file
    /// that never comes, again and again.
    fn make_beside(self: &Arc<Self>, directory: PathBuf, wanted: Filed) -> Making {
        let mut beside = self.beside.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(beside) = beside.as_ref().filter(|it| !it.making.is_finished()) {
            return beside.told;
        }
        // The mark is there before a run is told anything: the environment may end in the next moment.
        let staged = directory.join(STAGED);
        let failed = staged.exists();
        let begun = std::fs::create_dir_all(&directory).and_then(|()| File::create(&staged));
        let told = if failed || begun.is_err() {
            Making::Failed
        } else {
            Making::Beside
        };
        let filer = self.clone();
        let stop = self.shutdown.child_token();
        let stopped = stop.clone();
        let making = async move {
            !filer.made(&directory, wanted, &stopped).await && !stopped.is_cancelled()
        };
        *beside = Some(Beside {
            making: tokio::spawn(making),
            told,
            choice: wanted.choice,
            stop,
            staged,
        });
        told
    }

    /// Ends the making of a file for another choice than `choice`: it would tell what the person took out since. Whether one for
    /// this choice is being made.
    pub(crate) async fn stop_other(&self, choice: Seq) -> bool {
        let (other, making) = {
            let mut beside = self.beside.lock().unwrap_or_else(PoisonError::into_inner);
            let other = beside.take_if(|it| it.choice != Some(choice));
            let making = beside.as_ref().is_some_and(|it| !it.making.is_finished());
            (other, making)
        };
        if let Some(other) = other {
            other.stop.cancel();
            let failed = other.making.await.unwrap_or(true);
            // The person's choice ended it, not a failure: the file of the new one may be promised (CORE-E-071).
            if !failed && other.told == Making::Beside && !self.shutdown.is_cancelled() {
                let _ = std::fs::remove_file(&other.staged);
            }
        }
        making
    }

    async fn made(&self, directory: &Path, wanted: Filed, stop: &CancellationToken) -> bool {
        let staged = directory.join(STAGED);
        let made = tokio::select! { biased;
            () = stop.cancelled() => Err(FilerError::Stopped),
            made = self.paged(directory, &staged, wanted) => made,
        };
        if let Err(error) = &made {
            tracing::warn!(%error, "the history file could not be made from the stored journal");
            if matches!(error, FilerError::Pages(HistoryPagesError::TooLarge)) {
                self.too_large().push(wanted.choice);
            }
            // Half a file only takes room; the empty one says that the last making failed.
            let _ = File::create(&staged);
        }
        made.is_ok()
    }

    async fn paged(
        &self,
        directory: &Path,
        staged: &Path,
        wanted: Filed,
    ) -> Result<(), FilerError> {
        std::fs::create_dir_all(directory)?;
        let choices = match wanted.choice {
            Some(choice) => self.choices(choice).await?,
            None => Vec::new(),
        };
        let out = BufWriter::new(File::create(staged)?);
        let mut pages = HistoryPages::new(out, wanted.first_message, choices, self.bound);
        let mut after = Seq::ZERO;
        loop {
            let page = self.source.page(after).await?;
            let Some(last) = page.iter().rev().find_map(sequence) else {
                break;
            };
            after = last;
            // A summary's section reads all that is held.
            pages = blocking(move || {
                pages.take(page)?;
                Ok(pages)
            })
            .await?;
        }
        let through = pages.finish()?;
        let through = through
            .filter(|through| *through >= wanted.through)
            .ok_or(FilerError::Behind)?;
        let mut out = pages.into_inner();
        let filed = Filed { through, ..wanted };
        out.write_all(tqa_context::filed_line(filed).as_bytes())?;
        out.flush()?;
        std::fs::rename(staged, directory.join("history.md"))?;
        Ok(())
    }

    /// Every choice of what is left out up to the event `last`, which is one: only with all of them is it known what belongs into
    /// the file, so of a gateway that can't say them such a journal is read twice.
    async fn choices(&self, last: Seq) -> Result<Vec<Vec<LeftOutPart>>, FilerError> {
        if let Some(choices) = self.source.choices(last).await? {
            // `last` is a choice itself. Without it the file would hold what the person has just taken out, and say that it is of
            // that choice (CORE-E-064).
            if choices.last().is_none_or(|(seq, _)| *seq != last) {
                return Err(FilerError::Behind);
            }
            return Ok(choices.into_iter().map(|(_, parts)| parts).collect());
        }
        let mut choices = Vec::new();
        let mut after = Seq::ZERO;
        loop {
            let page = self.source.page(after).await?;
            after = page
                .iter()
                .rev()
                .find_map(sequence)
                .ok_or(FilerError::Behind)?;
            choices.extend(page.into_iter().filter_map(|frame| match frame {
                ServerFrame::Event {
                    seq,
                    event: Event::HistoryLeftOut { parts },
                    ..
                } if seq <= last => Some(parts),
                _ => None,
            }));
            if after >= last {
                return Ok(choices);
            }
        }
    }

    /// Waits until no file is being made.
    pub async fn settled(&self) {
        let beside = self
            .beside
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(beside) = beside {
            let _ = beside.making.await;
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, HistoryPagesError> + Send + 'static,
) -> Result<T, FilerError> {
    Ok(spawn_blocking(work)
        .await
        .map_err(|_| FilerError::Stopped)??)
}

fn sequence(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event { seq, .. } | ServerFrame::PermissionRequest { seq, .. } => Some(*seq),
        ServerFrame::Error { seq, .. } => *seq,
        _ => None,
    }
}

/// Takes away what the files in `directory` tell of the task when they were made for another choice than `choice`: the history
/// file, and, when none is being made for this one (`making`), what a making left. That stays as an empty file, which says that
/// it didn't end.
pub(crate) fn forget_other_choice(
    directory: &Path,
    choice: Seq,
    making: bool,
) -> std::io::Result<()> {
    let there = |gone: std::io::Result<()>| match gone {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        gone => gone,
    };
    let filed = tqa_context::filed(directory).ok().flatten();
    if filed.is_some_and(|filed| filed.choice == Some(choice)) {
        return Ok(());
    }
    there(std::fs::remove_file(directory.join("history.md")))?;
    there(std::fs::remove_file(directory.join(".history.md.tmp")))?;
    if making {
        return Ok(());
    }
    let staged = directory.join(STAGED);
    // One that was being made goes on writing into a file that nobody finds.
    let left = staged.exists();
    there(std::fs::remove_file(&staged))?;
    if left {
        File::create(&staged)?;
    }
    Ok(())
}

/// Whether `frames` lack something of the task's history: they begin at a summary, or a left-out part is put away.
pub(crate) fn is_cut(frames: &[ServerFrame]) -> bool {
    frames.iter().any(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::HistoryHead(_) | Event::PutAway(_),
                ..
            }
        )
    })
}
