//! The worker's side of "send after this" (GW-I-129/130, GW-U-078): messages wait while the task's run is in progress
//! and go out as one turn when it ends; a run that fails or is stopped drops those a person typed (`stops`). A turn the
//! runtime refuses as busy (it journals a run's end just before its run task has finished, or a message arrives before
//! the run it started is journaled) is put back and waits for the run's end and a short backoff, never retried in a loop.
mod linked;
mod servers;
mod stops;
use super::{SandboxManager, Slot};
use crate::{GatewayError, actions::held};
use std::{
    sync::{Mutex, PoisonError, atomic::Ordering},
    time::Duration,
};
use tokio::time::Instant;
use tqa_sandbox::ReadinessSource as _;
use tqa_types::{ClientFrame, ConversationId};

/// The first wait after a busy refusal, and the longest.
const FIRST_BACKOFF: Duration = Duration::from_millis(250);
const MAX_BACKOFF: Duration = Duration::from_secs(4);

/// What the hand-over does with a queued channel wake (C-15).
enum Hand {
    /// It goes to the runtime as any message does.
    Over,
    /// It was withdrawn: a sandbox started after it still runs a runtime too old to read it.
    Withdrawn,
    /// It waits while the sandbox is replaced.
    Replacing,
}

/// A turn handed to the runtime and not yet seen to start a run.
struct Turn {
    /// Its messages' rows, to put back on a busy refusal.
    rows: Vec<(String, uuid::Uuid)>,
    /// The latest lifecycle event's sequence when it went out: a later one means the runtime took it.
    lifecycle: i64,
    /// When it went out: past the bound without a new lifecycle event, messages stop waiting for it.
    at: Instant,
    /// Its host keys' delivery, whose placeholders go if the runtime doesn't take it (ADR-0037 §3).
    delivery: Option<uuid::Uuid>,
}

/// One conversation's turn in flight and its busy backoff.
#[derive(Default)]
pub(super) struct Turns {
    state: Mutex<TurnState>,
}

#[derive(Default)]
struct TurnState {
    turn: Option<Turn>,
    /// Messages wait until then after a busy refusal.
    not_before: Option<Instant>,
    backoff: Option<Duration>,
    /// Since when the link has been ready without a break; `None` while it isn't.
    ready_since: Option<Instant>,
    /// Since when it hasn't been, as the passes found it.
    away_since: Option<Instant>,
    /// It was logged that something waits for it; said once for each time it is away.
    away_said: bool,
    /// Since when a turn waits for the runtime to learn its new servers while an operation needs the link (GW-I-483).
    changed_since: Option<Instant>,
    /// The link the last pass found, by its registration: whatever was written into an earlier one may not have been read.
    link: Option<uuid::Uuid>,
    /// When unconfirmed messages were last looked for.
    checked: Option<Instant>,
    /// A hand-over's outcome whose write failed (a full disk, GW-I-550): its rows and their state, written first on the
    /// next pass, so they never stay being sent.
    unrecorded: Option<(Vec<(String, uuid::Uuid)>, &'static str)>,
}

impl Turns {
    fn lock(&self) -> std::sync::MutexGuard<'_, TurnState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The link has been down for `bound`: longer than any redial, so its runtime takes no turn any more.
    pub(super) fn link_gone(&self, bound: Duration) -> bool {
        self.lock()
            .away_since
            .is_some_and(|since| since.elapsed() >= bound)
    }

    /// The sandbox is gone, and what it was handed is settled: no turn of its is waited for, nor its link.
    pub(super) fn forget(&self) {
        *self.lock() = TurnState::default();
    }

    /// The next try waits a backoff that doubles up to 4 s.
    fn back_off(&self) {
        let mut state = self.lock();
        let wait = state
            .backoff
            .map_or(FIRST_BACKOFF, |last| (last * 2).min(MAX_BACKOFF));
        state.backoff = Some(wait);
        state.not_before = Some(Instant::now() + wait);
    }

    /// No turn in flight: nothing sent that a busy refusal would put back.
    pub(super) fn idle(&self) -> bool {
        self.lock().turn.is_none()
    }

    /// A turn in flight with `rows`, as a delivery records it (for the slot table's tests).
    #[cfg(test)]
    pub(super) fn hold_for_test(&self, rows: Vec<(String, uuid::Uuid)>) {
        self.lock().turn = Some(Turn {
            rows,
            lifecycle: 0,
            at: Instant::now(),
            delivery: None,
        });
    }
}

/// A queued message's text and attachments, from its stored frame.
pub(super) fn part(bytes: Option<&[u8]>) -> Result<held::Part, GatewayError> {
    let bytes = bytes.ok_or(GatewayError::StoreUnavailable)?;
    match ClientFrame::parse(bytes).map_err(|_| GatewayError::StoreUnavailable)? {
        ClientFrame::UserMessage {
            text,
            attachments,
            lead_brief,
            team_wake,
            channel_wake,
            origin,
            ..
        } => Ok(held::Part {
            text,
            attachments,
            lead_brief,
            team_wake,
            channel_wake,
            origin,
        }),
        _ => Err(GatewayError::StoreUnavailable),
    }
}

/// A message claimed for a turn.
struct Claimed {
    key: String,
    user: uuid::Uuid,
    ordinal: i64,
    held: bool,
}

/// Whether `part` is a wake of a watcher whose stop by the agent or the person was journaled after it was queued at
/// `queued` (GW-I-423): `stops` holds each such watcher's latest stop, by when the gateway stored it.
fn stopped_watcher(
    part: &held::Part,
    queued: time::OffsetDateTime,
    stops: &[(String, time::OffsetDateTime)],
) -> bool {
    match part.origin.as_deref() {
        Some(tqa_types::TurnOrigin::Watcher { watcher }) => stops
            .iter()
            .any(|(stopped, at)| stopped == watcher && *at > queued),
        _ => false,
    }
}

/// The latest run lifecycle event: its sequence, its kind, when the gateway stored it and its run.
struct Latest {
    seq: i64,
    kind: String,
    at: time::OffsetDateTime,
    run: Option<String>,
}

impl Latest {
    /// The run it leaves open.
    fn open(&self) -> Option<&str> {
        matches!(self.kind.as_str(), "run.started" | "run.resumed")
            .then_some(self.run.as_deref())
            .flatten()
    }
}

impl SandboxManager {
    /// The link saw the runtime refuse a message as busy: `true` when it was this worker's turn, which the next pass
    /// puts back; `false` for anything else (the refusal then reaches clients as before).
    pub(crate) fn busy_refused(&self, id: &ConversationId) -> bool {
        let Ok(slots) = self.slots.lock() else {
            return false;
        };
        let Some(slot) = slots.get(id) else {
            return false;
        };
        if slot.turns.lock().turn.is_none() {
            return false;
        }
        slot.busy.store(true, Ordering::Release);
        slot.notify.notify_one();
        true
    }

    /// Writes a hand-over's outcome that couldn't be written (GW-I-550), then puts back what the runtime refused as
    /// busy, and what was sent but never taken, to wait again. Each pass does this before [`Self::deliver_held`], and
    /// also past the sandbox's lifetime, when nothing is delivered: a message left as being sent by a gateway that
    /// stopped would otherwise hold the retirement forever (GW-I-555).
    pub(super) async fn take_back_held(
        &self,
        id: &ConversationId,
        slot: &Slot,
    ) -> Result<(), GatewayError> {
        self.record_outcome(slot).await?;
        self.put_back(id, slot).await?;
        self.reclaim(id, slot).await
    }

    /// Delivers what waits: every queued action in order, except that messages wait while the run is in progress (or
    /// a turn just sent hasn't started one yet, or a busy backoff runs), and then go out together as one turn.
    /// Returns whether the task is gone, deleted or purged: then nothing is delivered, and its sandbox goes too.
    pub(super) async fn deliver_held(
        &self,
        id: &ConversationId,
        slot: &Slot,
    ) -> Result<bool, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let messages = held::route(id);
        // The common pass has nothing queued: two indexed lookups in one statement. A deleted task is asked for here,
        // before a hand-over that may fail on every pass: a runtime whose connection died never hears of the delete.
        let now = self.bounded(async {
            Ok(sqlx::query!("SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued') AS \"waiting!\", NOT EXISTS(SELECT 1 FROM conversations WHERE id=$1 AND state='active') AS \"gone!\"", conversation)
                .fetch_one(&self.services.pool).await?)
        }).await?;
        if now.gone || !now.waiting {
            return Ok(now.gone);
        }
        let latest = self.latest_lifecycle(conversation).await?;
        // What a person wrote after they pressed Stop goes before what waited already.
        let words_after = match &latest {
            Some(latest) => self.drop_after(id, conversation, &messages, latest).await?,
            None => None,
        };
        let mut hold = latest
            .as_ref()
            .is_some_and(|latest| matches!(latest.kind.as_str(), "run.started" | "run.resumed"))
            || self.backing_off(slot, latest.as_ref())
            // Take over (ADR-0039 section 6): no queued turn starts until the hand-back, which wakes them.
            || crate::screen::taken_over(id);
        if hold {
            self.mark_waiting(id, conversation, &messages).await?;
        } else if self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                let caps = super::lease::Caps::of(
                    &self.services.settings.current().limits,
                    self.config.io_timeout(),
                );
                super::lease::yields_to_waiter(&mut connection, conversation, &messages, caps).await
            })
            .await?
        {
            // A task that queued first waits on this workspace: this one's turns wait their turn, and the admission
            // pass hands the workspace over (GW-I-248). Other queued actions still go.
            hold = true;
            self.nudge_admission();
        }
        loop {
            let queued = self.bounded(async {
                Ok(sqlx::query!("SELECT key,user_id,route,queued_frame FROM idempotency WHERE conversation_id=$1 AND execution_status='queued' AND (NOT $2 OR route<>$3) ORDER BY ordinal LIMIT 1", conversation, hold, messages)
                    .fetch_optional(&self.services.pool).await?)
            }).await?;
            let Some(queued) = queued else {
                return Ok(false);
            };
            self.linked(id, slot).await?;
            let hand = if queued.route == messages {
                self.knows_its_servers(id, slot).await?;
                self.withhold_wake(
                    id,
                    conversation,
                    (&queued.key, queued.user_id),
                    queued.queued_frame.as_deref(),
                )
                .await?
            } else {
                Hand::Over
            };
            match hand {
                Hand::Over => {}
                Hand::Withdrawn => continue,
                // The sandbox is on its way out: the wake stays queued for the one that replaces it.
                Hand::Replacing => return Ok(false),
            }
            if queued.route == messages {
                let lifecycle = latest.as_ref().map_or(0, |latest| latest.seq);
                // Boxed: minting the turn's host keys enlarges its future (clippy::large_futures).
                Box::pin(self.deliver_turn(id, slot, (lifecycle, words_after))).await?;
                hold = true;
            } else {
                let bytes = queued.queued_frame.ok_or(GatewayError::StoreUnavailable)?;
                let frame =
                    ClientFrame::parse(&bytes).map_err(|_| GatewayError::StoreUnavailable)?;
                self.deliver_one(id, frame, (&queued.key, queued.user_id))
                    .await?;
            }
        }
    }

    /// A channel's wake about to go to a runtime below revision 16, which couldn't parse it (ADR-0014's amendment of 20
    /// Nov 2026, A4, A10; C-15 of 21 Nov 2026), or a turn no person typed (a watcher's or another task's, ADR-0042)
    /// about to go to one below 17, which would refuse its `origin`. An upgrade needs nothing from people: a sandbox
    /// older than the turn (it predates the environment's current image) is replaced, as an administrator's stop does
    /// (the task resumes on its files, at its environment's current image), and the turn waits queued for the new one. A
    /// sandbox that started after the turn already runs the current image, so replacing it can't help: the turn is
    /// withdrawn, for a channel's wake the channel told once that the member can't be woken, and for another task's
    /// message its sender told in a turn from this task (review of #270, F3). This runs only between runs (messages
    /// wait for a run's end), so a run in progress is never cut short. The choice rests on stored times, so a gateway
    /// restart neither repeats nor loses it; the channel's notice is stored with the withdrawal, while a sender's notice
    /// follows it, so a gateway that stops between the two leaves that sender untold (review of #270, round 2: rare,
    /// as it needs a target still on an older runtime after an upgrade).
    async fn withhold_wake(
        &self,
        id: &ConversationId,
        conversation: uuid::Uuid,
        (key, user): (&str, uuid::Uuid),
        frame: Option<&[u8]>,
    ) -> Result<Hand, GatewayError> {
        let Some((_, revision)) = self.services.links.sandbox(id) else {
            return Ok(Hand::Over);
        };
        if revision >= tqa_types::WATCHERS_REVISION {
            return Ok(Hand::Over);
        }
        let Some(Ok(ClientFrame::UserMessage {
            text,
            channel_wake,
            origin,
            ..
        })) = frame.map(ClientFrame::parse)
        else {
            return Ok(Hand::Over);
        };
        let needs = match (&channel_wake, &origin) {
            (_, Some(_)) => tqa_types::WATCHERS_REVISION,
            (Some(_), None) => tqa_types::CHANNEL_WAKE_REVISION,
            (None, None) => return Ok(Hand::Over),
        };
        if revision >= needs {
            return Ok(Hand::Over);
        }
        let older = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT s.created_at < i.created_at AS \"older!\" FROM sandbox_instances s \
                     JOIN idempotency i ON i.conversation_id = s.conversation_id \
                     WHERE s.conversation_id = $1 AND i.key = $2 AND i.user_id = $3",
                    conversation,
                    key,
                    user
                )
                .fetch_optional(&self.services.pool)
                .await?
                .unwrap_or(false))
            })
            .await?;
        if older {
            tracing::info!(conversation_id = %id, revision,
                "a turn waits while the task's sandbox is replaced: its runtime is too old to read it");
            self.retire_for_switch(id, super::Teardown::RuntimeUpdate)?;
            return Ok(Hand::Replacing);
        }
        if let Some(wake) = channel_wake {
            return self.withdraw_wake(id, (key, user), &wake, revision).await;
        }
        // A watcher's turn: its watcher ran in a sandbox that is gone, so nobody waits to be told. Another task's
        // message: its sender waits for an answer, so it is told (review of #270, F3), unless this is that notice.
        self.bounded(async {
            sqlx::query!(
                "DELETE FROM idempotency WHERE key = $1 AND user_id = $2 AND execution_status = 'queued'",
                key,
                user
            )
            .execute(&self.services.pool)
            .await?;
            Ok(())
        })
        .await?;
        if !self.say_back(id, (key, user), origin.as_deref(), text) {
            tracing::info!(conversation_id = %id, revision,
                "a watcher's turn was withdrawn: the task's replaced sandbox still runs a runtime too old to read it");
        }
        Ok(Hand::Withdrawn)
    }

    /// For another task's message withdrawn here, hands it to the gateway to tell its sender (review of #270, F3);
    /// never for such a notice itself. Whether it was another task's message.
    fn say_back(
        &self,
        id: &ConversationId,
        (key, user): (&str, uuid::Uuid),
        origin: Option<&tqa_types::TurnOrigin>,
        text: String,
    ) -> bool {
        let Some(tqa_types::TurnOrigin::Task { task, hop, .. }) = origin else {
            return false;
        };
        if crate::task_messages::is_undelivered(key) {
            return true;
        }
        let undelivered = crate::task_messages::Undelivered {
            key: key.to_owned(),
            person: user,
            sender: task.clone(),
            target: id.clone(),
            hop: *hop,
            text,
            why: crate::task_messages::Why::TooOld,
        };
        self.tell_senders(id, vec![undelivered]);
        tracing::info!(conversation_id = %id,
            "a task message was withdrawn: the task's replaced sandbox still runs a runtime too old to read it");
        true
    }

    /// Withdraws a channel's wake its member's runtime can't read, and tells the channel once.
    async fn withdraw_wake(
        &self,
        id: &ConversationId,
        (key, user): (&str, uuid::Uuid),
        wake: &tqa_types::ChannelWake,
        revision: u16,
    ) -> Result<Hand, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let channel = uuid::Uuid::parse_str(wake.channel.as_str())
            .map_err(|_| GatewayError::StoreUnavailable)?;
        let said = self
            .bounded(async {
                let mut transaction = self.services.pool.begin().await?;
                sqlx::query!(
                    "DELETE FROM idempotency WHERE key = $1 AND user_id = $2 AND execution_status = 'queued'",
                    key,
                    user
                )
                .execute(&mut *transaction)
                .await?;
                // Named as Members names it to everyone, never by its task's title (SEC-044): the page shows its owner
                // the title of their own unnamed agent from the notice's member id (C-15).
                let name = crate::channels::wake::member_name(&mut transaction, (channel, conversation)).await?;
                let said = crate::channels::wake::unreachable(
                    &mut transaction,
                    (channel, conversation),
                    &name,
                    "runtime",
                )
                .await?;
                transaction.commit().await?;
                Ok(said)
            })
            .await?;
        if let Some(seq) = said {
            self.services.channels.published(channel, seq);
        }
        tracing::info!(conversation_id = %id, revision,
            "a channel wake was withheld: the task's replaced sandbox still runs a runtime too old to read it");
        Ok(Hand::Withdrawn)
    }

    async fn deliver_one(
        &self,
        id: &ConversationId,
        mut frame: ClientFrame,
        (key, user): (&str, uuid::Uuid),
    ) -> Result<(), GatewayError> {
        // Kept uploads go in before the snapshot, so the run's changes never count them (ADR-0030's amendment).
        crate::files::kept::before_delivery(&self.services, &self.config, id, &mut frame).await;
        crate::files::changes::before_delivery(&self.services, &self.config, id, &frame).await;
        self.bounded(self.services.links.deliver(id, frame)).await?;
        self.bounded(async {
            sqlx::query!("UPDATE idempotency SET execution_status='delivered',updated_at=CURRENT_TIMESTAMP WHERE key=$1 AND user_id=$2 AND execution_status='queued'", key, user)
                .execute(&self.services.pool).await?;
            Ok(())
        })
        .await
    }

    /// Every waiting message that fits, as one user turn, in order; the rest wait for the next turn. The messages are
    /// claimed (`sending`) in the transaction that decides they go out, so a cancel either wins before it (they never
    /// go out) or finds them sent (409): never "cancelled" for a message the agent got.
    /// Marks (or unmarks) the channel wakes among `keys` as handed to `conversation`'s runtime.
    async fn mark_handed(
        &self,
        conversation: uuid::Uuid,
        keys: &[String],
        handed: bool,
    ) -> Result<(), GatewayError> {
        self.bounded(async {
            sqlx::query!(
                "UPDATE channel_wakes SET handed = $3 WHERE conversation_id = $1 AND key = ANY($2)",
                conversation,
                keys,
                handed
            )
            .execute(&self.services.pool)
            .await?;
            Ok(())
        })
        .await
    }

    async fn deliver_turn(
        &self,
        id: &ConversationId,
        slot: &Slot,
        (lifecycle, words_after): (i64, Option<i64>),
    ) -> Result<(), GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let Some((rows, frame)) = self.claim_turn(id, words_after).await? else {
            return Ok(());
        };
        let keys: Vec<String> = rows.iter().map(|row| row.key.clone()).collect();
        let users: Vec<uuid::Uuid> = rows.iter().map(|row| row.user).collect();
        let (mut frame, delivery) = self.with_host_keys(id, frame, &users).await;
        // The turn is in flight before the runtime can answer it: a busy refusal right away still finds it.
        slot.turns.lock().turn = Some(Turn {
            rows: keys.iter().cloned().zip(users.iter().copied()).collect(),
            lifecycle,
            at: Instant::now(),
            delivery,
        });
        // A channel's wake in this turn is the one its run is charged to (ADR-0014's amendment of 20 Nov 2026, A5):
        // marked before the hand-over, since the run may start before anything after it, and unmarked if it fails.
        let wakes = matches!(
            &frame,
            ClientFrame::UserMessage {
                channel_wake: Some(_),
                ..
            }
        );
        let handed = self
            .while_sending(&keys, &users, async {
                // Kept uploads go in before the snapshot, so the run's changes never count them (ADR-0030's amendment).
                crate::files::kept::before_delivery(&self.services, &self.config, id, &mut frame)
                    .await;
                crate::files::changes::before_delivery(&self.services, &self.config, id, &frame)
                    .await;
                // Its bound counts from the hand-over: copying kept uploads in and the snapshot take what they take.
                if let Some(turn) = slot.turns.lock().turn.as_mut() {
                    turn.at = Instant::now();
                }
                if wakes {
                    self.mark_handed(conversation, &keys, true).await?;
                }
                self.bounded(self.services.links.deliver(id, frame)).await
            })
            .await;
        let status = if handed.is_ok() {
            "delivered"
        } else {
            "queued"
        };
        // Unmarked (harmless for a wake whose mark failed) before the outcome is written, which happens either way.
        let mut unmarked = Ok(());
        if handed.is_err() {
            slot.turns.lock().turn = None;
            self.drop_host_keys(delivery).await;
            if wakes {
                unmarked = self.mark_handed(conversation, &keys, false).await;
            }
        }
        if let Err(error) = self.write_outcome(&keys, &users, status).await {
            // Kept, and written first on the next pass: never left being sent.
            let rows = keys.into_iter().zip(users).collect();
            slot.turns.lock().unrecorded = Some((rows, status));
            return Err(error);
        }
        unmarked?;
        handed?;
        // Only a turn that waited is news to the clients (an ordinary message to an idle task isn't).
        if rows.iter().any(|row| row.held) {
            let sent = rows.iter().map(|row| row.ordinal.to_string()).collect();
            self.notify_queue(id, Some(sent)).await;
        }
        Ok(())
    }

    /// Runs a hand-over's `work`, marking its rows as still being sent every `io_timeout` meanwhile: being sent counts as
    /// in flight for 3 x `io_timeout` from the last write (`lease::turn_in_flight`), and copying kept uploads in and the
    /// snapshot have no bound of their own that short. A failed mark is logged; the hand-over goes on.
    async fn while_sending<T>(
        &self,
        keys: &[String],
        users: &[uuid::Uuid],
        work: impl std::future::Future<Output = T>,
    ) -> T {
        let every = self.config.io_timeout();
        let marks = async {
            let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            loop {
                ticks.tick().await;
                self.still_sending(keys, users).await;
            }
        };
        tokio::select! {
            done = work => done,
            () = marks => unreachable!("the marks go on until the hand-over ends"),
        }
    }

    /// Marks a hand-over's rows as still being sent now; a failure is logged.
    async fn still_sending(&self, keys: &[String], users: &[uuid::Uuid]) {
        let marked = self.bounded(async {
            sqlx::query!("UPDATE idempotency SET updated_at=CURRENT_TIMESTAMP WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[])) AND execution_status='sending'", keys, users)
                .execute(&self.services.pool).await?;
            Ok(())
        }).await;
        if let Err(error) = marked {
            tracing::warn!(
                code = error.code(),
                "a hand-over in progress wasn't marked as still being sent"
            );
        }
    }

    /// Records a hand-over's outcome on its rows still being sent.
    async fn write_outcome(
        &self,
        keys: &[String],
        users: &[uuid::Uuid],
        status: &str,
    ) -> Result<(), GatewayError> {
        self.bounded(async {
            sqlx::query!("UPDATE idempotency SET execution_status=$3,updated_at=CURRENT_TIMESTAMP WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[])) AND execution_status='sending'", keys, users, status)
                .execute(&self.services.pool).await?;
            Ok(())
        }).await
    }

    /// Writes an outcome the last hand-over couldn't; kept until it is written.
    async fn record_outcome(&self, slot: &Slot) -> Result<(), GatewayError> {
        let Some((rows, status)) = slot.turns.lock().unrecorded.clone() else {
            return Ok(());
        };
        let (keys, users): (Vec<String>, Vec<uuid::Uuid>) = rows.into_iter().unzip();
        self.write_outcome(&keys, &users, status).await?;
        slot.turns.lock().unrecorded = None;
        Ok(())
    }

    /// The turn with its run's host keys (ADR-0037 §2, §3), minted for the linked sandbox, and the delivery they belong
    /// to. Keys are a convenience, never a condition: when they can't be minted the turn goes without them.
    async fn with_host_keys(
        &self,
        id: &ConversationId,
        mut frame: ClientFrame,
        senders: &[uuid::Uuid],
    ) -> (ClientFrame, Option<uuid::Uuid>) {
        let ClientFrame::UserMessage { host_keys, .. } = &mut frame else {
            return (frame, None);
        };
        let (Ok(conversation), Some((sandbox, revision))) = (
            crate::conversations::uuid(id),
            self.services.links.sandbox(id),
        ) else {
            return (frame, None);
        };
        let settings = self.services.settings.current();
        if revision < tqa_types::HOST_KEYS_REVISION {
            self.too_old_for_keys(id, senders, &settings).await;
            return (frame, None);
        }
        let delivery = uuid::Uuid::now_v7();
        let minted = self
            .bounded(crate::host_keys::for_turn(
                &self.services.pool,
                (conversation, sandbox.as_str()),
                senders,
                (&settings.egress, self.config.egress.disabled),
                delivery,
            ))
            .await;
        match minted {
            Ok(grants) => *host_keys = grants,
            Err(error) => {
                tracing::warn!(conversation_id = %id, error = %error, "the turn goes without its host keys");
            }
        }
        (frame, Some(delivery))
    }

    /// A runtime older than revision 11 can't take keys (guardrails §8 keeps it linking): when the sender has keys the
    /// task could use, the task's streams say so in plain words, and the run goes ahead without them.
    async fn too_old_for_keys(
        &self,
        id: &ConversationId,
        senders: &[uuid::Uuid],
        settings: &crate::settings::Snapshot,
    ) {
        let keyed = self
            .bounded(crate::host_keys::would_have_keys(
                &self.services.pool,
                senders,
                (&settings.egress, self.config.egress.disabled),
            ))
            .await;
        if !matches!(keyed, Ok(true)) {
            return;
        }
        let notice = tqa_types::ServerFrame::Error {
            seq: None,
            code: tqa_types::ErrorCode::HostKeysUnsupported,
            message: "This environment is too old to use your keys; rebuild it.".into(),
            retryable: false,
            target: None,
            cause: None,
        };
        if let Err(error) = self.services.events.control(id, notice) {
            tracing::debug!(
                code = error.code(),
                "the host keys notice could not be published"
            );
        }
    }

    /// Drops the placeholders of a turn the runtime didn't take; a failure leaves them to the next turn's minting.
    async fn drop_host_keys(&self, delivery: Option<uuid::Uuid>) {
        let Some(delivery) = delivery else {
            return;
        };
        let dropped = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                crate::host_keys::drop_delivery(&mut connection, delivery).await
            })
            .await;
        if dropped.is_err() {
            tracing::warn!("an undelivered turn's placeholders stay until the next turn");
        }
    }

    /// Claims the waiting messages that fit one turn (locking them against a concurrent cancel) and builds the turn. A
    /// watcher's wakes still waiting when its stop by the agent or the person was journaled are withdrawn first, as a
    /// cancel would (GW-I-423): its output is no longer wanted. A later watcher under the same id wakes the task again.
    /// With `words_after`, the first press of the last run's Stop, what a person wrote after it comes first.
    async fn claim_turn(
        &self,
        id: &ConversationId,
        words_after: Option<i64>,
    ) -> Result<Option<(Vec<Claimed>, ClientFrame)>, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let messages = held::route(id);
        let (claimed, withdrawn) = self.bounded(async {
            let mut transaction = self.services.pool.begin().await?;
            let rows = sqlx::query!("SELECT key,user_id,ordinal AS \"ordinal!\",held,queued_frame,created_at FROM idempotency WHERE conversation_id=$1 AND route=$2 AND execution_status='queued' ORDER BY ordinal FOR UPDATE", conversation, messages)
                .fetch_all(&mut *transaction).await?;
            let stops = sqlx::query!("SELECT frame->'event'->>'watcher' AS \"watcher!\",max(created_at) AS \"at!\" FROM events WHERE conversation_id=$1 AND frame->'event'->>'type'='watcher.ended' AND frame->'event'->>'reason' IN ('stopped_by_agent','stopped_by_person') GROUP BY 1", conversation)
                .fetch_all(&mut *transaction).await?;
            let stops: Vec<(String, time::OffsetDateTime)> = stops.into_iter().map(|stop| (stop.watcher, stop.at)).collect();
            // The person may have lost the task since (GW-I-461). Read without a lock: whoever takes the right away holds
            // the share and then wants these rows; coming second, it finds the turn `sending`.
            if !rows.is_empty() && crate::workspaces::may_run::why_not(&mut transaction, conversation).await?.is_some() {
                let turns = rows.into_iter().map(|row| (row.key, row.user_id)).collect();
                super::access::end_turns(&mut transaction, turns).await?;
                transaction.commit().await?;
                return Ok((None, true));
            }
            let parts = rows.iter().map(|row| part(row.queued_frame.as_deref())).collect::<Result<Vec<_>, _>>()?;
            // A channel's wake whose agent isn't in that channel any more goes, deleted as `withdraw_wake` does (GW-I-463).
            let wakes: Vec<_> = parts
                .iter()
                .map(|part| (conversation, part.channel_wake.as_deref().map(crate::channels::wake::channel_of)))
                .collect();
            let elsewhere = crate::channels::wake::gone(&mut transaction, &wakes).await?;
            let (old_wakes, waiting): (Vec<_>, Vec<_>) =
                rows.into_iter().zip(parts).zip(elsewhere).partition(|(_, elsewhere)| *elsewhere);
            let (keys, users): (Vec<String>, Vec<uuid::Uuid>) =
                old_wakes.into_iter().map(|((row, _), _)| (row.key, row.user_id)).unzip();
            if !keys.is_empty() {
                sqlx::query!("DELETE FROM idempotency WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))", &keys, &users)
                    .execute(&mut *transaction).await?;
            }
            let (gone, stay): (Vec<_>, Vec<_>) = waiting
                .into_iter()
                .map(|(turn, _)| turn)
                // A sandbox's end notice is no wake: a later sandbox's watcher of the same id never withdraws it.
                .partition(|(row, part)| {
                    !row.key.starts_with(crate::watchers::ENDED_KEY) && stopped_watcher(part, row.created_at, &stops)
                });
            let withdrawn: (Vec<String>, Vec<uuid::Uuid>) = gone.into_iter().map(|(row, _)| (row.key, row.user_id)).unzip();
            let (mut first, later): (Vec<_>, Vec<_>) = stay.into_iter().partition(|(row, part)| {
                !part.alone() && words_after.is_some_and(|stop| row.ordinal > stop)
            });
            first.extend(later);
            let (kept, parts): (Vec<_>, Vec<_>) = first.into_iter().unzip();
            if !withdrawn.0.is_empty() {
                sqlx::query!("UPDATE idempotency SET execution_status='cancelled',execution_error=NULL,updated_at=CURRENT_TIMESTAMP WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))", &withdrawn.0, &withdrawn.1)
                    .execute(&mut *transaction).await?;
            }
            let withdrew = !withdrawn.0.is_empty() || !keys.is_empty();
            if parts.is_empty() {
                transaction.commit().await?;
                return Ok((None, withdrew));
            }
            let (taken, frame) = held::join(&parts);
            let claimed: Vec<Claimed> = kept
                .into_iter()
                .take(taken)
                .map(|row| Claimed { key: row.key, user: row.user_id, ordinal: row.ordinal, held: row.held })
                .collect();
            let keys: Vec<String> = claimed.iter().map(|row| row.key.clone()).collect();
            let users: Vec<uuid::Uuid> = claimed.iter().map(|row| row.user).collect();
            // Sent as a run, a message to a leading lead is no longer the lead's to read: its team copy is never read (GW-I-307).
            sqlx::query!("UPDATE idempotency SET execution_status='sending',team_copy_channel=NULL,team_copy_seq=NULL,updated_at=CURRENT_TIMESTAMP WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))", &keys, &users)
                .execute(&mut *transaction).await?;
            transaction.commit().await?;
            Ok((Some((claimed, frame)), withdrew))
        })
        .await?;
        if withdrawn {
            self.notify_queue(id, None).await;
        }
        Ok(claimed)
    }

    /// Messages that wait are held ones, whenever they arrived (a message right after another, before its run is
    /// journaled, waits too): listed and told, and a person's are dropped with a run that fails.
    async fn mark_waiting(
        &self,
        id: &ConversationId,
        conversation: uuid::Uuid,
        messages: &str,
    ) -> Result<(), GatewayError> {
        let marked = self.bounded(async {
            Ok(sqlx::query!("UPDATE idempotency SET held=true WHERE conversation_id=$1 AND route=$2 AND execution_status='queued' AND NOT held", conversation, messages)
                .execute(&self.services.pool).await?.rows_affected())
        }).await?;
        if marked > 0 {
            self.notify_queue(id, None).await;
        }
        Ok(())
    }

    /// Whether messages wait: out a busy backoff, or for the answer to the turn in flight. That turn is forgotten once a
    /// later lifecycle event shows the runtime took it, or past the bound (3 x `io_timeout`, then `reclaim`'s). Until
    /// then no other turn goes: a busy refusal names no turn, and the slot keeps one, so a second turn sent before the
    /// first was answered replaced it, and the refusals put back only the last; the others stayed recorded as sent and
    /// never reached the task (GW-I-550, found in a real try on 21 Dec 2026).
    fn backing_off(&self, slot: &Slot, latest: Option<&Latest>) -> bool {
        let mut state = slot.turns.lock();
        let now = Instant::now();
        let ended = state.turn.as_ref().map(|turn| {
            let started = latest.is_some_and(|latest| latest.seq > turn.lifecycle);
            let expired = now.saturating_duration_since(turn.at) > self.config.io_timeout() * 3;
            (started, expired)
        });
        if let Some((started, expired)) = ended {
            if started {
                state.backoff = None;
            }
            if started || expired {
                state.turn = None;
            }
        }
        state.turn.is_some() || state.not_before.is_some_and(|until| now < until)
    }

    /// A busy refusal puts the turn in flight back, to wait for the run's end and a backoff that doubles up to 4 s.
    /// The refusal and the turn stay in memory until the put-back commits: a write that fails (a full disk, GW-I-550)
    /// is tried again on the next pass, and the rows are locked and read again each time, so they go back once.
    async fn put_back(&self, id: &ConversationId, slot: &Slot) -> Result<(), GatewayError> {
        if !slot.busy.load(Ordering::Acquire) {
            return Ok(());
        }
        let rows = slot
            .turns
            .lock()
            .turn
            .as_ref()
            .map(|turn| turn.rows.clone());
        let Some(rows) = rows else {
            slot.busy.store(false, Ordering::Release);
            slot.turns.back_off();
            return Ok(());
        };
        let (keys, users): (Vec<String>, Vec<uuid::Uuid>) = rows.into_iter().unzip();
        let conversation = crate::conversations::uuid(id)?;
        self.bounded(async {
            let mut transaction = self.services.pool.begin().await?;
            let turns: Vec<super::access::Turn> = sqlx::query!("SELECT key,user_id FROM idempotency WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[])) AND execution_status IN ('sending','delivered') ORDER BY ordinal FOR UPDATE", &keys, &users)
                .fetch_all(&mut *transaction).await?.into_iter().map(|row| (row.key, row.user_id)).collect();
            // Withdrawn for good, not kept for later, once the person may not run the task (GW-I-461). Taking the access away
            // cancels this turn itself, except one with a run's start stored after it: that one ends here.
            if crate::workspaces::may_run::why_not(&mut transaction, conversation).await?.is_some() {
                super::access::end_turns(&mut transaction, turns).await?;
            } else {
                let (keys, users): (Vec<String>, Vec<uuid::Uuid>) = turns.into_iter().unzip();
                sqlx::query!("UPDATE idempotency SET execution_status='queued',held=true,updated_at=CURRENT_TIMESTAMP WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))", &keys, &users)
                    .execute(&mut *transaction).await?;
            }
            transaction.commit().await?;
            Ok(())
        }).await?;
        // Put back: only now is the refusal answered and the turn no longer in flight.
        slot.busy.store(false, Ordering::Release);
        slot.turns.back_off();
        let turn = slot.turns.lock().turn.take();
        if let Some(turn) = turn {
            self.drop_host_keys(turn.delivery).await;
        }
        tracing::info!(conversation_id = %id, "the runtime was busy; the messages wait for its run to end");
        self.notify_queue(id, None).await;
        Ok(())
    }

    /// Messages sent but never confirmed by a lifecycle event after them go back to waiting: the gateway restarted
    /// before the runtime started a run on them, or the runtime's busy refusal went with a dead link, so the turn in
    /// flight (kept in memory) is gone. A runtime that did take them starts a run within seconds, and a link that was
    /// down replays that `run.started` from the runtime's log first; so this waits until the link has been ready, and
    /// the messages sent, for three `io_timeout`s, with no run in progress. Looked for at most once per that bound. While a
    /// run goes, a Stop of it goes out again instead: on a link the last pass didn't know at once, else after that bound.
    async fn reclaim(&self, id: &ConversationId, slot: &Slot) -> Result<(), GatewayError> {
        let bound = self.config.io_timeout() * 3;
        let now = Instant::now();
        let ready = self.services.links.is_ready(id).await;
        let link = self.services.links.link(id).ok().map(|(link, _)| link);
        let (new, due) = {
            let mut state = slot.turns.lock();
            if !ready {
                state.ready_since = None;
                state.away_since.get_or_insert(now);
                state.link = None;
                return Ok(());
            }
            state.away_since = None;
            state.away_said = false;
            let since = *state.ready_since.get_or_insert(now);
            let recent = state
                .checked
                .is_some_and(|at| now.saturating_duration_since(at) < bound);
            let due = now.saturating_duration_since(since) >= bound && !recent;
            if due {
                state.checked = Some(now);
            }
            let new = std::mem::replace(&mut state.link, link) != link;
            (new, due)
        };
        if !new && !due {
            return Ok(());
        }
        let conversation = crate::conversations::uuid(id)?;
        let latest = self.latest_lifecycle(conversation).await?;
        if latest
            .as_ref()
            .is_some_and(|latest| matches!(latest.kind.as_str(), "run.started" | "run.resumed"))
        {
            let Some(run) = latest.as_ref().and_then(Latest::open) else {
                return Ok(());
            };
            let ago = if new { Duration::ZERO } else { bound };
            return self.stop_again(id, run, ago).await;
        }
        if !due {
            return Ok(());
        }
        let after = latest.map(|latest| latest.at);
        let reclaimed = self.bounded(async {
            Ok(sqlx::query_scalar!("UPDATE idempotency SET execution_status='queued',held=true,updated_at=CURRENT_TIMESTAMP WHERE conversation_id=$1 AND route=$2 AND execution_status IN ('sending','delivered') AND team_copy_seq IS NULL AND updated_at > COALESCE($3,'-infinity'::timestamptz) AND updated_at < CURRENT_TIMESTAMP-make_interval(secs=>$4) RETURNING ordinal", conversation, held::route(id), after, bound.as_secs_f64())
                .fetch_all(&self.services.pool).await?)
        }).await?;
        if !reclaimed.is_empty() {
            slot.turns.lock().turn = None;
            tracing::warn!(conversation_id = %id, count = reclaimed.len(), "messages sent but never taken go out again");
            self.notify_queue(id, None).await;
        }
        Ok(())
    }

    async fn latest_lifecycle(
        &self,
        conversation: uuid::Uuid,
    ) -> Result<Option<Latest>, GatewayError> {
        self.bounded(async {
            // The run named by the frame's envelope, else by its event.
            Ok(sqlx::query!("SELECT seq,lifecycle AS \"lifecycle!\",created_at,COALESCE(run_id,frame->'event'->>'run_id') AS run FROM events WHERE conversation_id=$1 AND lifecycle IS NOT NULL ORDER BY seq DESC LIMIT 1", conversation)
                .fetch_optional(&self.services.pool).await?
                .map(|row| Latest { seq: row.seq, kind: row.lifecycle, at: row.created_at, run: row.run }))
        })
        .await
    }

    /// Tells the task's open streams; a notice that can't be delivered is logged, never a failure of the work.
    pub(super) async fn notify_queue(&self, id: &ConversationId, sent: Option<Vec<String>>) {
        let published = self
            .bounded(held::publish(
                &self.services.pool,
                &self.services.events,
                id,
                sent,
            ))
            .await;
        if let Err(error) = published {
            tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
        }
    }
}
