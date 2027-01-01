//! Forward-only schema and the bounded `PostgreSQL` connection boundary.

use crate::{GatewayConfig, GatewayError, GatewaySecrets};
use secrecy::ExposeSecret;
use sqlx::{
    Connection, PgConnection, PgPool,
    migrate::{Migrate, MigrateError},
    postgres::{PgConnectOptions, PgDatabaseError, PgPoolOptions},
};
use std::{
    str::FromStr,
    sync::{Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

/// The checked-in forward-only migrations applied before serving requests.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// How long a pooled connection stays idle, and lives at most, before the pool replaces it: sqlx's own defaults,
/// written here so that a library update can't move them.
pub(crate) const POOL_IDLE: Duration = Duration::from_mins(10);
pub(crate) const POOL_LIFETIME: Duration = Duration::from_mins(30);

/// SQLSTATE `lock_not_available`: a statement waited for a lock longer than `lock_timeout`.
const LOCK_NOT_AVAILABLE: &str = "55P03";

/// The pool that names a lock timeout's holder, set once by [`connect`] (one gateway per process).
static HOLDERS: OnceLock<PgPool> = OnceLock::new();

/// The `application_name` of every connection the gateway opens. A holder's statement is shown only for sessions
/// with this name: another client's statement (an operator's psql under the same role) may hold literal values.
pub(crate) const APPLICATION: &str = "tqa-gateway";

/// At most one holder read at a time, and one per this interval: a stuck row with many waiters gives many lock
/// timeouts, and each read takes a pool connection that requests need in the middle of the incident.
pub(crate) const HOLDER_READ_INTERVAL: Duration = Duration::from_secs(5);
static HOLDER_READS: HolderReads = HolderReads::new();

/// A pooled statement waits for a lock half the I/O bound (5 s at the default 10 s), so a held row ends the wait
/// with SQLSTATE 55P03, which names the row and lets its holder be read, before the statement bound would end it
/// as a bare timeout.
pub(crate) fn lock_timeout(io: Duration) -> Duration {
    (io / 2).max(Duration::from_millis(500))
}

/// The server ends a session idle inside a transaction for three I/O bounds. Every bounded transaction is dropped
/// at one bound and rolled back when its connection returns to the pool, so only one that escaped its bound waits
/// that long, holding its rows.
pub(crate) fn idle_in_transaction_timeout(io: Duration) -> Duration {
    io.saturating_mul(3)
}

fn base_options(
    config: &GatewayConfig,
    secrets: &GatewaySecrets,
) -> Result<PgConnectOptions, GatewayError> {
    let options = PgConnectOptions::from_str(secrets.database_url.expose_secret())
        .map_err(|_| GatewayError::Configuration("database connection options are invalid"))?;
    Ok(session_options(options, config.io_timeout()))
}

/// The settings every connection gets: the statement bound, UTC, the gateway's application name, and no query compiler.
/// The server compiles a statement whose planned cost is high, and a connection that did so once keeps 21 MB for the rest
/// of its life; the gateway's statements are short, and compiling took longer than running them (GW-I-586).
fn session_options(options: PgConnectOptions, io: Duration) -> PgConnectOptions {
    let timeout_ms = io.as_millis().to_string();
    options.application_name(APPLICATION).options([
        ("statement_timeout", timeout_ms.as_str()),
        ("timezone", "UTC"),
        ("jit", "off"),
    ])
}

/// The pool's connections add the lock and idle-transaction bounds. The migration connection doesn't: a migration
/// may wait for a lock on purpose (another gateway migrating holds sqlx's advisory lock).
pub(crate) fn pooled_options(base: PgConnectOptions, io: Duration) -> PgConnectOptions {
    let lock = lock_timeout(io).as_millis().to_string();
    let idle = idle_in_transaction_timeout(io).as_millis().to_string();
    base.options([
        ("lock_timeout", lock.as_str()),
        ("idle_in_transaction_session_timeout", idle.as_str()),
    ])
}

pub(crate) fn pool_options(config: &GatewayConfig) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(config.limits.database_connections)
        .acquire_timeout(config.io_timeout())
        .idle_timeout(POOL_IDLE)
        .max_lifetime(POOL_LIFETIME)
}

pub(crate) async fn connect(
    config: &GatewayConfig,
    secrets: &GatewaySecrets,
    cancel: &CancellationToken,
) -> Result<PgPool, GatewayError> {
    let base = base_options(config, secrets)?;
    let pooled = pooled_options(base.clone(), config.io_timeout());
    let pool = named(
        "database connection",
        Box::pin(crate::io::bounded(config.io_timeout(), cancel, async {
            pool_options(config)
                .connect_with(pooled)
                .await
                .map_err(GatewayError::from)
        })),
    )
    .await?;
    named(
        "database migrations",
        migrate_alone(config, &base, &pool, cancel),
    )
    .await?;
    // A second connect in the same process (tests) keeps the first pool here; the report then says it couldn't read.
    let _ = HOLDERS.set(pool.clone());
    Ok(pool)
}

/// Names a start-up step's failure, as `app::step` does for the steps after the database (GW-U-060, GW-U-071).
async fn named<T>(
    step: &'static str,
    future: impl std::future::Future<Output = Result<T, GatewayError>>,
) -> Result<T, GatewayError> {
    future
        .await
        .map_err(|error| crate::startup::failed(step, error))
}

pub(crate) async fn migrate(
    config: &GatewayConfig,
    pool: &PgPool,
    cancel: &CancellationToken,
) -> Result<(), GatewayError> {
    crate::io::bounded(config.io_timeout(), cancel, async {
        MIGRATOR
            .run(pool)
            .await
            .map_err(|error| migration_failed(&error))?;
        crate::workspaces::backend::fill(pool, config.backend).await?;
        Ok(())
    })
    .await
}

/// The SQLSTATE condition names the gateway logs beside a failed migration's state; any other state is logged by
/// its SQLSTATE alone (GW-I-513).
const CONDITIONS: &[(&str, &str)] = &[
    ("53100", "disk_full"),
    ("53200", "out_of_memory"),
    ("53300", "too_many_connections"),
    ("53400", "configuration_limit_exceeded"),
    ("57P01", "admin_shutdown"),
    ("57P02", "crash_shutdown"),
    ("57P03", "cannot_connect_now"),
    ("57014", "query_canceled"),
    ("58030", "io_error"),
    ("40P01", "deadlock_detected"),
    ("55P03", "lock_not_available"),
    ("42501", "insufficient_privilege"),
    ("25006", "read_only_sql_transaction"),
    ("XX001", "data_corrupted"),
    ("XX002", "index_corrupted"),
];

/// A failed migration run, logged at ERROR with the migration's version when there is one, the SQLSTATE and its
/// condition name, and a reason of fixed words; never the server's message or the error's own text, which can carry
/// values (GW-I-513). The installer reads the line: a full disk and a newer release's database get their own words.
/// A recorded migration past this release's newest is a newer release's, and so is the error (GW-I-485); one below it
/// is a record that doesn't match, and the error stays the store's failure, without the statement or the address an
/// `sqlx` error may hold.
pub(crate) fn migration_failed(error: &MigrateError) -> GatewayError {
    const ENDED: &str = "the connection to the database ended";
    const UNMATCHED: &str = "the database's record doesn't match this release";
    let newest = MIGRATOR.iter().map(|migration| migration.version).max();
    let newer = match error {
        MigrateError::VersionMissing(applied) => newest.filter(|known| applied > known),
        _ => None,
    };
    let (version, cause, reason) = match error {
        MigrateError::Execute(cause) => (None, Some(cause), ""),
        MigrateError::ExecuteMigration(cause, version) => (Some(*version), Some(cause), ""),
        MigrateError::Source(_) => (None, None, "this release's migrations couldn't be read"),
        // Back to an older release without restoring the database first: the installer points to the restore.
        MigrateError::VersionMissing(version) if newer.is_some() => {
            (Some(*version), None, "a newer release made it")
        }
        MigrateError::VersionMismatch(version) => {
            (Some(*version), None, "it changed after it was applied")
        }
        MigrateError::Dirty(version) => {
            (Some(*version), None, "an earlier start left it unfinished")
        }
        // Below this release's newest: a record that doesn't match, not a newer release's (GW-I-485).
        MigrateError::VersionMissing(version)
        | MigrateError::VersionNotPresent(version)
        | MigrateError::VersionTooOld(version, _)
        | MigrateError::VersionTooNew(version, _) => (Some(*version), None, UNMATCHED),
        // The drivers' refusals, and whatever a later sqlx adds: still a line.
        _ => (None, None, "sqlx refused the migrations"),
    };
    let sqlstate = match cause {
        Some(sqlx::Error::Database(database)) => database.code().map(std::borrow::Cow::into_owned),
        _ => None,
    };
    let condition = sqlstate.as_deref().and_then(|state| {
        CONDITIONS
            .iter()
            .find(|(known, _)| *known == state)
            .map(|(_, name)| *name)
    });
    let reason = match cause {
        None => reason,
        Some(sqlx::Error::Io(_)) => ENDED,
        // The server ended the session: a shutdown, a crash (a full disk can stop PostgreSQL itself) or a restart.
        Some(sqlx::Error::Database(_))
            if sqlstate.as_deref().is_some_and(|s| s.starts_with("57P0")) =>
        {
            ENDED
        }
        Some(sqlx::Error::Database(_)) => "the database refused it",
        Some(_) => "the migration failed",
    };
    tracing::error!(
        version,
        sqlstate,
        condition,
        reason,
        "a database migration failed"
    );
    match (error, newer) {
        (MigrateError::VersionMissing(applied), Some(known)) => GatewayError::NewerDatabase {
            applied: *applied,
            known,
        },
        _ => GatewayError::StoreUnavailable,
    }
}

/// How long the start-up migrations may go without progress before the start ends by name: three I/O bounds. A
/// slow disk is progress, however long it takes (GW-I-504, GW-I-506); a session that holds the migrations' table or
/// sqlx's lock and does nothing is not (GW-I-507, GW-I-508).
pub(crate) fn migrations_stall(io: Duration) -> Duration {
    io.saturating_mul(3)
}

/// The migrations on a connection of their own, without the pool's lock bound and without a statement bound: no
/// bound on their total either, only on going without progress ([`migrations_stall`]), which a watcher on the pool
/// reads. `backend::fill` after them keeps its own I/O bound.
async fn migrate_alone(
    config: &GatewayConfig,
    options: &PgConnectOptions,
    pool: &PgPool,
    cancel: &CancellationToken,
) -> Result<(), GatewayError> {
    let io = config.io_timeout();
    let (mut connection, pid) = crate::io::bounded(io, cancel, async {
        let mut connection = PgConnection::connect_with(options).await?;
        // A migration may run long, and sqlx's lock is waited for on purpose: the watcher bounds both.
        sqlx::query!("SELECT set_config('statement_timeout', '0', false)")
            .fetch_one(&mut connection)
            .await?;
        let pid = sqlx::query_scalar!(r#"SELECT pg_backend_pid() AS "pid!""#)
            .fetch_one(&mut connection)
            .await?;
        // A start that ends before its migrations do (stopped, killed, cut) leaves a statement the server would run
        // to its end, keeping sqlx's lock for the next start: the server notices a gone client only when it next
        // writes to it, or, with this, within 2 s (GW-I-509, GW-I-512). A server without it still migrates.
        if sqlx::query!("SELECT set_config('client_connection_check_interval', '2000', false)")
            .fetch_one(&mut connection)
            .await
            .is_err()
        {
            tracing::warn!("the database server doesn't check for gone clients; a cut start's migration runs to its end");
        }
        Ok((connection, pid))
    })
    .await?;
    tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(GatewayError::Cancelled),
        stalled = watch(pool, pid, io) => return Err(stalled),
        result = MIGRATOR.run(&mut connection) => result.map_err(|error| migration_failed(&error))?,
    }
    crate::io::bounded(io, cancel, async {
        // The statement bound again, so that a fill cut at its I/O bound doesn't go on holding its rows (GW-I-511).
        let bound = io.as_millis().to_string();
        sqlx::query!("SELECT set_config('statement_timeout', $1, false)", bound)
            .fetch_one(&mut connection)
            .await?;
        // Workspaces an earlier release made, that no task used, run where that release ran them (migration 0112).
        crate::workspaces::backend::fill(&mut connection, config.backend).await?;
        connection.close().await.map_err(GatewayError::from)
    })
    .await
}

/// What one look at the migrations saw: how many are recorded (none while sqlx's table is missing, locked or
/// unreadable), and whether the migration session is at work, or a session it waits for is (another gateway in one
/// long migration, GW-I-508).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Look {
    done: Option<i64>,
    working: bool,
    wait: Option<String>,
}

/// A session at work: running, and not waiting for a lock, for its client or for an extension. Waits on I/O, the
/// WAL, a buffer or a sleep are work: a slow disk is exactly that.
fn at_work(state: Option<&str>, wait_event_type: Option<&str>) -> bool {
    state == Some("active") && !matches!(wait_event_type, Some("Lock" | "Client" | "Extension"))
}

async fn look(pool: &PgPool, pid: i32, io: Duration) -> Look {
    let activity = tokio::time::timeout(
        io,
        sqlx::query!(
            r#"SELECT a.state, a.wait_event_type, a.wait_event,
                      ARRAY(SELECT coalesce(b.state, '') || ':' || coalesce(b.wait_event_type, '')
                            FROM pg_stat_activity b WHERE b.pid = ANY (pg_blocking_pids(a.pid))) AS "holders!"
               FROM pg_stat_activity a WHERE a.pid = $1"#,
            pid
        )
        .fetch_optional(pool),
    )
    .await;
    let (working, wait) = match activity {
        Ok(Ok(Some(row))) => (
            at_work(row.state.as_deref(), row.wait_event_type.as_deref())
                || row.holders.iter().any(|holder| {
                    let (state, kind) = holder.split_once(':').unwrap_or((holder, ""));
                    at_work(Some(state), Some(kind).filter(|kind| !kind.is_empty()))
                }),
            row.wait_event_type
                .map(|kind| format!("{kind}:{}", row.wait_event.unwrap_or_default())),
        ),
        _ => (false, None),
    };
    let done = tokio::time::timeout(
        io,
        sqlx::query_scalar!(r#"SELECT count(*) AS "done!" FROM _sqlx_migrations"#).fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok);
    Look {
        done,
        working,
        wait,
    }
}

/// Reads the migration in work into `migration`, by version and description: the first of this release's that
/// sqlx's table doesn't record, or none once every one is (GW-I-494). Left as it was when the table can't be read
/// within `io` (not made yet, or held by another session).
async fn in_work(pool: &PgPool, io: Duration, migration: &mut Option<(i64, &'static str)>) {
    let applied = tokio::time::timeout(io, async {
        let mut connection = pool.acquire().await.ok()?;
        connection
            .list_applied_migrations(&MIGRATOR.table_name)
            .await
            .ok()
    })
    .await
    .ok()
    .flatten();
    if let Some(applied) = applied {
        *migration = MIGRATOR
            .iter()
            .find(|candidate| {
                !candidate.migration_type.is_down_migration()
                    && !applied.iter().any(|done| done.version == candidate.version)
            })
            .map(|candidate| (candidate.version, &*candidate.description));
    }
}

/// The migration in work for a line, by version and description: read again while the count answered (`seen`), else
/// the last one read (GW-I-494).
async fn migration_named(
    pool: &PgPool,
    io: Duration,
    seen: &Look,
    migration: &mut Option<(i64, &'static str)>,
) -> (Option<i64>, Option<&'static str>) {
    if seen.done.is_some() {
        in_work(pool, io, migration).await;
    }
    migration.unzip()
}

/// Watches the migrations until they go [`migrations_stall`] without progress, and then gives the timeout that
/// names the step. Progress is a migration recorded (also by another gateway whose lock this one waits for), or the
/// migration session at work. Each one done is logged, and a long one every I/O bound, with the migration in work
/// by version and description, as is the line that ends the start (GW-I-494). The migration in work is read only
/// for those two lines, and only while sqlx's table answers; otherwise the last one read is named.
async fn watch(pool: &PgPool, pid: i32, io: Duration) -> GatewayError {
    let stall = migrations_stall(io);
    let every = (io / 4).max(Duration::from_millis(100));
    let total = MIGRATOR.migrations.len();
    let mut done = None;
    let mut migration = None;
    let mut moved = Instant::now();
    let mut said = moved;
    loop {
        tokio::time::sleep(every).await;
        let seen = look(pool, pid, io).await;
        let now = Instant::now();
        if seen.done.is_some() && seen.done != done {
            done = seen.done;
            (moved, said) = (now, now);
            tracing::info!(done, total, "database migrations done so far");
            continue;
        }
        if seen.working {
            moved = now;
            if now.duration_since(said) >= io {
                said = now;
                let (version, description) = migration_named(pool, io, &seen, &mut migration).await;
                tracing::info!(
                    done,
                    total,
                    version,
                    description,
                    wait = seen.wait.as_deref(),
                    "a database migration is still working"
                );
            }
        }
        if now.duration_since(moved) >= stall {
            let (version, description) = migration_named(pool, io, &seen, &mut migration).await;
            tracing::warn!(
                done,
                total,
                version,
                description,
                wait = seen.wait.as_deref(),
                seconds = stall.as_secs(),
                "the database migrations made no progress"
            );
            return GatewayError::Timeout;
        }
    }
}

/// A statement that waited past `lock_timeout`, with the row it waited for when the server named one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockTimeout {
    /// The server's context line, for example `while updating tuple (0,5) in relation "workspaces"`.
    pub(crate) context: Option<String>,
    /// The relation named in that line.
    pub(crate) relation: Option<String>,
}

impl LockTimeout {
    /// The lock timeout inside `error`, if that is what it is.
    pub(crate) fn of(error: &sqlx::Error) -> Option<Self> {
        let database = error
            .as_database_error()?
            .try_downcast_ref::<PgDatabaseError>()?;
        (database.code() == LOCK_NOT_AVAILABLE).then(|| {
            let context = database.r#where().map(str::to_owned);
            let relation = context.as_deref().and_then(relation_of);
            Self { context, relation }
        })
    }
}

/// The relation in a lock wait's context line: `... in relation "name"`.
fn relation_of(context: &str) -> Option<String> {
    let (_, rest) = context.split_once(" in relation \"")?;
    let (name, _) = rest.split_once('"')?;
    Some(name.to_owned())
}

/// A session that held what a timed-out statement waited for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Holder {
    pub(crate) pid: i32,
    /// It blocks a session still waiting for a lock (`pg_blocking_pids`). Otherwise it only holds a lock on the named
    /// table, which may or may not be the row the statement waited for: by the time it's read, that wait is over.
    pub(crate) blocking: bool,
    /// `pg_stat_activity.state`, for example `idle in transaction`.
    pub(crate) state: Option<String>,
    /// Seconds since its transaction began.
    pub(crate) transaction_seconds: Option<f64>,
    /// Seconds since its state last changed (for an idle transaction: how long it has sent nothing).
    pub(crate) state_seconds: Option<f64>,
    pub(crate) wait_event: Option<String>,
    /// Its last statement's first 160 characters, for the gateway's own sessions only (their values are bound
    /// parameters, so the text holds none); another client's reads "another client (statement not shown)".
    pub(crate) query: Option<String>,
}

/// The sessions holding what a timed-out statement waited for, read on another pool connection: whoever blocks a
/// session still waiting for a lock now (`pg_blocking_pids`), and whoever holds a lock on the named relation, each
/// marked as which. Real blockers first, then the oldest transaction, at most three.
pub(crate) async fn held_by(
    pool: &PgPool,
    relation: Option<&str>,
) -> Result<Vec<Holder>, sqlx::Error> {
    sqlx::query_as!(
        Holder,
        r#"WITH found AS (
               SELECT unnest(pg_blocking_pids(pid)) AS pid, true AS blocking FROM pg_stat_activity
               WHERE datname = current_database() AND wait_event_type = 'Lock'
             UNION ALL
               SELECT l.pid, false FROM pg_locks l
               WHERE $1::text IS NOT NULL AND l.granted AND l.locktype = 'relation'
                 AND l.relation = to_regclass($1::text) AND l.mode <> 'AccessShareLock'
           ), holders AS (
               SELECT pid, bool_or(blocking) AS blocking FROM found GROUP BY pid
           )
           SELECT a.pid AS "pid!",
                  h.blocking AS "blocking!",
                  a.state,
                  extract(epoch FROM clock_timestamp() - a.xact_start)::float8 AS transaction_seconds,
                  extract(epoch FROM clock_timestamp() - a.state_change)::float8 AS state_seconds,
                  a.wait_event_type || ':' || a.wait_event AS wait_event,
                  CASE WHEN a.application_name = $2
                       THEN left(regexp_replace(a.query, '\s+', ' ', 'g'), 160)
                       ELSE 'another client (statement not shown)' END AS query
           FROM pg_stat_activity a JOIN holders h ON h.pid = a.pid
           WHERE a.pid <> pg_backend_pid()
           ORDER BY h.blocking DESC, a.xact_start NULLS LAST
           LIMIT 3"#,
        relation,
        APPLICATION,
    )
    .fetch_all(pool)
    .await
}

/// One line naming the holders, for the log.
pub(crate) fn describe(holders: &[Holder]) -> String {
    if holders.is_empty() {
        return "no holder found (it may have ended)".to_owned();
    }
    holders
        .iter()
        .map(|holder| {
            format!(
                "pid {} {} ({}, transaction {:.1} s, state {:.1} s, waiting {}): {}",
                holder.pid,
                holder.state.as_deref().unwrap_or("unknown"),
                if holder.blocking {
                    "blocking a waiter"
                } else {
                    "holds a lock on the table"
                },
                holder.transaction_seconds.unwrap_or_default(),
                holder.state_seconds.unwrap_or_default(),
                holder.wait_event.as_deref().unwrap_or("no"),
                holder.query.as_deref().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The holder reads' gate: one in flight, one per [`HOLDER_READ_INTERVAL`], and a count of the lock timeouts that
/// got no read of their own.
pub(crate) struct HolderReads {
    state: Mutex<ReadState>,
}

struct ReadState {
    in_flight: bool,
    last: Option<Instant>,
    missed: u64,
}

impl HolderReads {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(ReadState {
                in_flight: false,
                last: None,
                missed: 0,
            }),
        }
    }

    /// A read may start at `now`: gives the lock timeouts since the last read that had none. `None` counts this one
    /// instead (a read is running, or the last began less than the interval ago).
    pub(crate) fn start(&self, now: Instant) -> Option<u64> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let recent = state
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < HOLDER_READ_INTERVAL);
        if state.in_flight || recent {
            state.missed = state.missed.saturating_add(1);
            return None;
        }
        state.in_flight = true;
        state.last = Some(now);
        Some(std::mem::take(&mut state.missed))
    }

    pub(crate) fn finish(&self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .in_flight = false;
    }
}

/// Ends a read however its task ends.
struct ReadDone(&'static HolderReads);

impl Drop for ReadDone {
    fn drop(&mut self) {
        self.0.finish();
    }
}

/// Notes a disk-full error (the database-stops design, D5), and logs a lock timeout with its row at once and, when this
/// process has a pool to read from and no read is due soon, its holders a moment later. Called from
/// `From<sqlx::Error>`; the caller's error is unchanged (`store_unavailable`).
pub(crate) fn report(error: &sqlx::Error) {
    let now = tokio::time::Instant::now();
    crate::db_disk_full::MARK.note_error(error, now);
    crate::db_slow::MARK.note_error(error, now);
    crate::db_retry::note(error);
    let Some(timeout) = LockTimeout::of(error) else {
        return;
    };
    let context = timeout.context.as_deref().unwrap_or("no context");
    tracing::warn!(
        relation = timeout.relation.as_deref().unwrap_or("unknown"),
        "a database statement waited past lock_timeout: {context}"
    );
    let (Some(pool), Ok(runtime)) = (HOLDERS.get(), tokio::runtime::Handle::try_current()) else {
        return;
    };
    let Some(missed) = HOLDER_READS.start(Instant::now()) else {
        return;
    };
    let pool = pool.clone();
    // Made before the task: a task dropped before its first poll still ends the read, so reads never stop for good.
    let done = ReadDone(&HOLDER_READS);
    runtime.spawn(async move {
        let _done = done;
        let since = if missed == 0 {
            String::new()
        } else {
            format!(" ({missed} more lock timeouts since the last read)")
        };
        if let Ok(holders) = held_by(&pool, timeout.relation.as_deref()).await {
            tracing::warn!(
                relation = timeout.relation.as_deref().unwrap_or("unknown"),
                "the lock timeout's holder: {}{since}",
                describe(&holders)
            );
        } else {
            tracing::warn!("the lock timeout's holder couldn't be read{since}");
        }
    });
}

/// An advisory lock the gateway queues on: admissions, settings, the secret store, idempotency keys, bootstrap
/// and the action store.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Queue {
    Key(i64),
    /// Keyed by `hashtextextended(name, 0)`.
    Named(&'static str),
}

/// Takes an advisory transaction lock with no lock bound, as before the pool's: only the statement bound ends the
/// wait (57014, as before), since a queue is waited for on purpose and the last of several queued admissions on a
/// slow Postgres must still get in. The pool's lock bound applies again from the next statement in the transaction.
pub(crate) async fn queue(connection: &mut PgConnection, queue: Queue) -> Result<(), sqlx::Error> {
    sqlx::query!("SELECT set_config('lock_timeout', '0', true)")
        .fetch_one(&mut *connection)
        .await?;
    match queue {
        Queue::Key(key) => {
            sqlx::query!("SELECT pg_advisory_xact_lock($1)", key)
                .execute(&mut *connection)
                .await?
        }
        Queue::Named(name) => {
            sqlx::query!(
                "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                name
            )
            .execute(&mut *connection)
            .await?
        }
    };
    sqlx::query!(
        "SELECT set_config('lock_timeout', reset_val, true) FROM pg_settings WHERE name = 'lock_timeout'"
    )
    .fetch_one(&mut *connection)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "db_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "db_migrations_tests.rs"]
mod migrations_tests;
