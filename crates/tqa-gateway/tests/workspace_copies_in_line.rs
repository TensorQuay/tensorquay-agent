//! Copies of workspaces go in a line, and a helper waits for its copy (18.6.6; found on 27 December 2026, when a server
//! was ended by its memory limit while it made three copies of one large workspace at once).
//! - GW-I-667: one copy at a time for each person, at most four in the whole server. One person's large copy doesn't hold
//!   up another's small one, however many wait behind it, one's own go in the order they were asked for, and one that fails
//!   gives its place on. Nothing is copied for one that waits, its kept uploads neither, and nothing at all for one that
//!   was deleted while it waited.
//! - GW-I-668: three helpers whose copies a restart cut short fail once each, the lead reads why and what to do, nothing
//!   half copied is left, and started again they work.
//! - GW-I-669: a helper isn't failed while its copy waits or is made, however long that takes; its ten minutes begin when
//!   the copy is there. One whose copy nobody makes any more fails after them.
//! - GW-I-696: a copy's outcome is stored in the end, whatever stands in its way: a store that is away, files that can't be
//!   removed, a copy that can't begin.
//! - GW-I-697: partial copies that can't be removed don't keep the server from starting.
//! - GW-I-876, GW-I-877: a helper works without a file that can't be copied and reads which; a copy that fails otherwise says
//!   what the lead can do.
//!
//! A copy that goes is held at its outcome: its files are there, and it keeps its place until the outcome is stored. One
//! that hasn't begun has none. The holds stay well under the store's lock timeout.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use same_instant::side_pool;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres};
use std::{os::unix::fs::PermissionsExt as _, path::PathBuf, time::Duration};
use support::{Fixture, TestResult};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TEAMS: &str = "[agent_teams]\nenabled = true\nmax_members = 6\n";
/// Long enough for a copy that may begin to have begun: these take a millisecond.
const SETTLES: Duration = Duration::from_millis(500);
/// What the copies hold.
const WORDS: &str = "The table of the third quarter.";

/// Waits, bounded, until `ready` holds.
async fn until<F: AsyncFn() -> Result<bool>>(what: &str, ready: F) -> TestResult {
    let deadline = tokio::time::Instant::now() + support::liveness();
    while !ready().await? {
        if tokio::time::Instant::now() > deadline {
            return Err(format!("never came: {what}").into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// A workspace is a folder, or a microVM's image.
#[derive(Clone, Copy)]
enum Kind {
    Folder,
    Image,
}

/// Where a workspace's words are: in its folder, or its whole image.
fn words(f: &Fixture, workspace: Uuid, kind: Kind) -> PathBuf {
    let root = f.config_storage_root().join("workspaces");
    match kind {
        Kind::Folder => root.join(workspace.to_string()).join("table.md"),
        Kind::Image => root.join(format!("{workspace}.ext4")),
    }
}

/// A workspace of the person's that holds [`WORDS`].
async fn workspace(f: &Fixture, cookie: &str, kind: Kind) -> Result<Uuid> {
    let (status, body) = support::call(
        f,
        Method::POST,
        "/api/v1/workspaces",
        cookie,
        (Some(json!({"name": "Files"})), None),
    )
    .await?;
    assert_eq!(status, 201, "{body}");
    let id: Uuid = body["id"].as_str().ok_or("id")?.parse()?;
    if matches!(kind, Kind::Image) {
        sqlx::query("UPDATE workspaces SET backend = 'firecracker' WHERE id = $1")
            .bind(id)
            .execute(&f.pool)
            .await?;
    }
    let path = words(f, id, kind);
    std::fs::create_dir_all(path.parent().ok_or("a folder")?)?;
    std::fs::write(path, WORDS)?;
    Ok(id)
}

async fn copy(f: &Fixture, cookie: &str, source: Uuid) -> Result<Uuid> {
    let (status, body) = support::call(
        f,
        Method::POST,
        &format!("/api/v1/workspaces/{source}/fork"),
        cookie,
        (Some(json!({"name": "Copy"})), None),
    )
    .await?;
    assert_eq!(status, 202, "{body}");
    Ok(body["id"].as_str().ok_or("id")?.parse()?)
}

/// Which of `copies` have begun, as far as their files say.
fn begun(f: &Fixture, copies: &[Uuid], kind: Kind) -> Vec<bool> {
    copies
        .iter()
        .map(|copy| words(f, *copy, kind).exists())
        .collect()
}

async fn states(f: &Fixture, copies: &[Uuid]) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT w.state FROM unnest($1::uuid[]) WITH ORDINALITY a(id, at) JOIN workspaces w ON w.id = a.id ORDER BY a.at",
    )
    .bind(copies)
    .fetch_all(&f.pool)
    .await?)
}

/// Every copy waits at its outcome until [`let_go`].
async fn hold_outcomes(f: &Fixture, side: &PgPool) -> Result<sqlx::pool::PoolConnection<Postgres>> {
    sqlx::query(
        "CREATE FUNCTION held_outcome() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_advisory_xact_lock_shared(4290667); RETURN NEW; END $$",
    )
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "CREATE TRIGGER held_outcome BEFORE UPDATE OF state ON workspaces FOR EACH ROW \
         WHEN (OLD.state = 'forking' AND NEW.state IN ('ready', 'failed')) EXECUTE FUNCTION held_outcome()",
    )
    .execute(&f.pool)
    .await?;
    let mut holder = side.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock(4290667)")
        .execute(&mut *holder)
        .await?;
    Ok(holder)
}

async fn let_go(mut holder: sqlx::pool::PoolConnection<Postgres>) -> TestResult {
    sqlx::query("SELECT pg_advisory_unlock(4290667)")
        .execute(&mut *holder)
        .await?;
    Ok(())
}

async fn one_at_a_time_for_each_person(pool: PgPool, kind: Kind) -> TestResult {
    support::run(pool, async |f| {
        let (_, one) = f.admin().await?;
        let (_, another) = f.member("another@example.invalid").await?;
        let large = workspace(f, &one, kind).await?;
        let small = workspace(f, &another, kind).await?;
        let side = side_pool(f).await?;
        let holder = hold_outcomes(f, &side).await?;
        // More than the server has places: a copy that waits for its person's turn may hold none of them.
        let mut mine = Vec::new();
        for _ in 0..5 {
            mine.push(copy(f, &one, large).await?);
        }
        until("the first copy", async || Ok(begun(f, &mine, kind)[0])).await?;
        // Another person's comes in after all five, and goes while the first one's still does.
        let theirs = copy(f, &another, small).await?;
        until("another person's copy", async || {
            Ok(words(f, theirs, kind).exists())
        })
        .await?;
        tokio::time::sleep(SETTLES).await;
        assert_eq!(
            begun(f, &mine, kind),
            [true, false, false, false, false],
            "one person's copies go one at a time"
        );
        assert_eq!(
            states(f, &mine).await?,
            ["forking"; 5],
            "those in line are still being made"
        );
        let_go(holder).await?;
        let mut all = mine.clone();
        all.push(theirs);
        until("every copy", async || {
            Ok(states(f, &all).await?.iter().all(|state| state == "ready"))
        })
        .await?;
        for id in &all {
            assert_eq!(std::fs::read_to_string(words(f, *id, kind))?, WORDS);
        }
        let ended: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM workspaces WHERE id = ANY($1) ORDER BY updated_at")
                .bind(&mine)
                .fetch_all(&f.pool)
                .await?;
        assert_eq!(ended, mine, "in the order they were asked for");
        Ok(())
    })
    .await
}

// TEST: GW-I-667
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_667_one_persons_folders_are_copied_one_at_a_time_and_anothers_passes(
    pool: PgPool,
) -> TestResult {
    one_at_a_time_for_each_person(pool, Kind::Folder).await
}

// TEST: GW-I-667
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_667_one_persons_images_are_copied_one_at_a_time_and_anothers_passes(
    pool: PgPool,
) -> TestResult {
    one_at_a_time_for_each_person(pool, Kind::Image).await
}

// TEST: GW-I-667
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_667_at_most_four_copies_go_in_the_whole_server(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        f.admin().await?;
        let mut people = Vec::new();
        for n in 1..=5 {
            let (_, cookie) = f.member(&format!("person-{n}@example.invalid")).await?;
            let source = workspace(f, &cookie, Kind::Folder).await?;
            people.push((cookie, source));
        }
        let side = side_pool(f).await?;
        let holder = hold_outcomes(f, &side).await?;
        let mut copies = Vec::new();
        for (cookie, source) in &people {
            copies.push(copy(f, cookie, *source).await?);
            // Each in its turn, so the fifth is the one that waits.
            let which = copies.len().min(4) - 1;
            until("a copy that has a place", async || {
                Ok(begun(f, &copies, Kind::Folder)[which])
            })
            .await?;
        }
        tokio::time::sleep(SETTLES).await;
        assert_eq!(
            begun(f, &copies, Kind::Folder),
            [true, true, true, true, false],
            "four places in the whole server"
        );
        let_go(holder).await?;
        until("every copy", async || {
            Ok(states(f, &copies)
                .await?
                .iter()
                .all(|state| state == "ready"))
        })
        .await
    })
    .await
}

// TEST: GW-I-667
/// The places are given on also after copies that fail: more of them than there are places, one after another.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_667_a_copy_that_fails_gives_its_place_on(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let too_large = workspace(f, &cookie, Kind::Folder).await?;
        let good = workspace(f, &cookie, Kind::Folder).await?;
        sqlx::query("UPDATE workspaces SET quota_bytes = 1048576 WHERE id = $1")
            .bind(too_large)
            .execute(&f.pool)
            .await?;
        std::fs::write(
            words(f, too_large, Kind::Folder).with_file_name("big.bin"),
            vec![7_u8; 2 << 20],
        )?;
        let mut copies = Vec::new();
        for _ in 0..5 {
            copies.push(copy(f, &cookie, too_large).await?);
        }
        copies.push(copy(f, &cookie, good).await?);
        until("the copy behind those that fail", async || {
            Ok(states(f, &copies)
                .await?
                .last()
                .is_some_and(|s| s == "ready"))
        })
        .await?;
        assert_eq!(
            states(f, &copies).await?,
            ["failed", "failed", "failed", "failed", "failed", "ready"]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-667
/// A helper's task may be deleted while its copy waits, and the copy goes with it: when its turn comes nothing is written,
/// and the one behind it is made.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_667_nothing_is_copied_for_one_deleted_while_it_waited(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let source = workspace(f, &cookie, Kind::Folder).await?;
        let side = side_pool(f).await?;
        let holder = hold_outcomes(f, &side).await?;
        let mut copies = Vec::new();
        for _ in 0..3 {
            copies.push(copy(f, &cookie, source).await?);
        }
        until("the first copy", async || {
            Ok(begun(f, &copies, Kind::Folder)[0])
        })
        .await?;
        // As a helper's task takes its copy along; a person can't delete one that is still being made. Bounded: a copy that
        // didn't wait stands at its held outcome, and its row is locked.
        let gone = sqlx::query(
            "UPDATE workspaces SET state = 'deleted', updated_at = CURRENT_TIMESTAMP WHERE id = $1 AND state = 'forking'",
        )
        .bind(copies[1])
        .execute(&f.pool);
        let deleted = tokio::time::timeout(support::liveness(), gone)
            .await
            .map_err(|_| "the second copy didn't wait: it stands at its outcome")??;
        assert_eq!(deleted.rows_affected(), 1);
        let_go(holder).await?;
        until("the copy behind it", async || {
            Ok(states(f, &copies)
                .await?
                .last()
                .is_some_and(|s| s == "ready"))
        })
        .await?;
        assert_eq!(states(f, &copies).await?, ["ready", "deleted", "ready"]);
        assert_eq!(
            begun(f, &copies, Kind::Folder),
            [true, false, true],
            "copied for nobody"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-667
/// The uploads the server keeps for a microVM workspace, up to 1 GiB of them, are a copy too: they wait for the same place.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_667_kept_uploads_wait_for_the_copys_place(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let source = workspace(f, &cookie, Kind::Image).await?;
        let kept = |workspace: Uuid| {
            f.config_storage_root()
                .join("staged")
                .join(workspace.to_string())
        };
        let uploads = kept(source).join("uploads");
        std::fs::create_dir_all(&uploads)?;
        std::fs::write(uploads.join("note.txt"), WORDS)?;
        let side = side_pool(f).await?;
        let holder = hold_outcomes(f, &side).await?;
        let copies = [
            copy(f, &cookie, source).await?,
            copy(f, &cookie, source).await?,
        ];
        until("the first copy", async || {
            Ok(begun(f, &copies, Kind::Image)[0])
        })
        .await?;
        tokio::time::sleep(SETTLES).await;
        assert!(kept(copies[0]).join("uploads").join("note.txt").exists());
        assert!(
            !kept(copies[1]).exists(),
            "its uploads were copied while it waited"
        );
        let_go(holder).await?;
        until("both copies", async || {
            Ok(states(f, &copies).await? == ["ready", "ready"])
        })
        .await?;
        for copy in copies {
            let note = kept(copy).join("uploads").join("note.txt");
            assert_eq!(std::fs::read_to_string(note)?, WORDS);
        }
        Ok(())
    })
    .await
}

/// A person's task in a run, as it is when it starts helpers: its id, its files, and its runtime with the runtime's token.
struct Lead {
    id: Uuid,
    files: Uuid,
    token: String,
    _runtime: support::runtime::Runtime,
}

async fn lead(f: &Fixture) -> Result<Lead> {
    f.admin().await?;
    let (person, _) = f.member("owner@example.invalid").await?;
    let conversation = f.conversation(person.id).await?;
    let runtime = f.runtime(&conversation).await?;
    f.gateway
        .events()
        .append(&conversation.id, support::started(1, "r-1")?)
        .await?;
    let id = Uuid::parse_str(conversation.id.as_str())?;
    let files = sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1")
        .bind(id)
        .fetch_one(&f.pool)
        .await?;
    let path = words(f, files, Kind::Folder);
    std::fs::create_dir_all(path.parent().ok_or("a folder")?)?;
    std::fs::write(path, WORDS)?;
    let token = f.backend.token(&conversation.id).ok_or("token")?;
    Ok(Lead {
        id,
        files,
        token: token.expose_secret().to_owned(),
        _runtime: runtime,
    })
}

/// A helper started with a copy of its own: its task and its copy.
async fn helper(f: &Fixture, token: &str, key: &str) -> Result<(Uuid, Uuid)> {
    let request = f
        .client
        .post(f.url("/runtime/teams/members"))
        .bearer_auth(token)
        .header("idempotency-key", key)
        .header("x-tqa-run-id", "r-1")
        .json(&json!({
            "role": "researcher", "workspace": "own_copy",
            "brief": {"objective": "Find the Q3 revenue by region.", "output": "A table.",
                      "boundaries": "Don't edit the reports."},
        }));
    let (status, body) = support::send_retrying(request).await?;
    assert_eq!(status, 201, "{body}");
    let field = |name: &str| -> Result<Uuid> {
        Ok(body["member"][name]
            .as_str()
            .ok_or("a member's id")?
            .parse()?)
    };
    Ok((field("conversation")?, field("workspace_id")?))
}

async fn member_state(f: &Fixture, helper: Uuid) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT state FROM agent_team_members WHERE conversation_id = $1")
            .bind(helper)
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn first_turns(f: &Fixture, helper: Uuid) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key = $2",
    )
    .bind(helper)
    .bind(format!("team-start:{helper}"))
    .fetch_one(&f.pool)
    .await?)
}

/// What the lead was told of helpers that failed, in order.
async fn told(f: &Fixture, leading: Uuid) -> Result<Vec<String>> {
    let bodies: Vec<Value> = sqlx::query_scalar(
        "SELECT m.body FROM channel_messages m JOIN agent_teams t ON t.channel_id = m.channel_id \
         WHERE t.lead_conversation = $1 AND m.type = 'notice' AND m.body->>'kind' = 'member_failed' ORDER BY m.seq",
    )
    .bind(leading)
    .fetch_all(&f.pool)
    .await?;
    Ok(bodies
        .iter()
        .map(|body| body["text"].as_str().unwrap_or_default().to_owned())
        .collect())
}

// TEST: GW-I-668
/// The server goes while helpers' copies are being made: no copy is stored as ready before the restart, whether it had
/// begun or waited in line. The trigger stays until the new server has marked them, so none slips through at the last moment.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_668_helpers_whose_copies_a_restart_cut_short_say_so_and_work_when_started_again(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        sqlx::query(
            "CREATE FUNCTION lost_outcome() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN RAISE EXCEPTION 'the gateway stopped'; END $$",
        )
        .execute(&f.pool)
        .await?;
        sqlx::query(
            "CREATE TRIGGER lost_outcome BEFORE UPDATE OF state ON workspaces FOR EACH ROW \
             WHEN (OLD.state = 'forking' AND NEW.state = 'ready') EXECUTE FUNCTION lost_outcome()",
        )
        .execute(&f.pool)
        .await?;
        let (mut helpers, mut copies) = (Vec::new(), Vec::new());
        for key in ["c-1", "c-2", "c-3"] {
            let (helper, copy) = helper(f, &lead.token, key).await?;
            helpers.push(helper);
            copies.push(copy);
        }
        until("a copy that has begun", async || {
            Ok(begun(f, &copies, Kind::Folder)[0])
        })
        .await?;
        assert_eq!(states(f, &copies).await?, ["forking", "forking", "forking"]);
        f.restart().await?;
        sqlx::query("DROP TRIGGER lost_outcome ON workspaces")
            .execute(&f.pool)
            .await?;
        for helper in &helpers {
            until("a helper that failed", async || {
                Ok(member_state(f, *helper).await? == "failed")
            })
            .await?;
        }
        // Once each, with the reason and what to do; which names the helpers got is not this case's.
        let told = told(f, lead.id).await?;
        assert_eq!(told.len(), 3, "{told:?}");
        for text in &told {
            assert!(
                text.ends_with(
                    "couldn't start: the server restarted while the lead task's files were copied; start it again."
                ),
                "{text}"
            );
        }
        assert_eq!(
            begun(f, &copies, Kind::Folder),
            [false, false, false],
            "nothing half copied is left"
        );
        assert_eq!(
            std::fs::read_to_string(words(f, lead.files, Kind::Folder))?,
            WORDS,
            "the lead's own files are as they were"
        );
        for key in ["c-4", "c-5", "c-6"] {
            let (helper, copy) = helper(f, &lead.token, key).await?;
            until("the first turn of one started again", async || {
                Ok(first_turns(f, helper).await? == 1)
            })
            .await?;
            assert_eq!(states(f, &[copy]).await?, ["ready"]);
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-668
/// Files that are too large for a copy fail at every try: the lead is told another way, not to start it again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_668_a_helper_whose_files_are_too_large_for_a_copy_says_so(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        sqlx::query("UPDATE workspaces SET quota_bytes = 1048576 WHERE id = $1")
            .bind(lead.files)
            .execute(&f.pool)
            .await?;
        std::fs::write(
            words(f, lead.files, Kind::Folder).with_file_name("big.bin"),
            vec![7_u8; 2 << 20],
        )?;
        let (helper, _) = helper(f, &lead.token, "c-1").await?;
        until("a helper that failed", async || {
            Ok(member_state(f, helper).await? == "failed")
        })
        .await?;
        let told = told(f, lead.id).await?;
        assert!(
            matches!(&told[..], [text] if text.ends_with(
                "couldn't start: the lead task's files are too large for a copy; start it on the lead's own files."
            )),
            "{told:?}"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-876
/// A lead goes on working while its files are copied: one file that can't be read fails neither the copy nor the helper, whose
/// first words say what its copy is without.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_876_a_helper_works_without_a_file_that_cant_be_copied_and_reads_which(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        let long = "n".repeat(250);
        let of_the_lead = |name: &str| words(f, lead.files, Kind::Folder).with_file_name(name);
        std::fs::write(of_the_lead(&long), WORDS)?;
        std::fs::write(of_the_lead("closed.bin"), WORDS)?;
        std::fs::set_permissions(
            of_the_lead("closed.bin"),
            std::fs::Permissions::from_mode(0o000),
        )?;
        let (helper, copy) = helper(f, &lead.token, "c-1").await?;
        until("its first turn", async || {
            Ok(first_turns(f, helper).await? == 1)
        })
        .await?;
        assert_eq!(states(f, &[copy]).await?, ["ready"]);
        for name in ["table.md", long.as_str()] {
            let path = words(f, copy, Kind::Folder).with_file_name(name);
            assert_eq!(std::fs::read_to_string(path)?, WORDS);
        }
        let task: tqa_types::ConversationId = helper.to_string().parse()?;
        let mut runtime = f.runtime_for(&task).await?;
        let tqa_types::ClientFrame::UserMessage { text, .. } = runtime.action().await? else {
            return Err("not a message".into());
        };
        assert!(
            text.ends_with(
                " 1 file or folder of the lead's couldn't be copied and is missing or incomplete in your copy: \
                 \"closed.bin\". Ask your lead if you need what is missing."
            ),
            "{text}"
        );
        assert!(told(f, lead.id).await?.is_empty());
        Ok(())
    }))
    .await
}

// TEST: GW-I-877
/// A copy that fails for a reason nobody knows more of says what the lead can do, as the others do.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_877_a_copy_that_fails_otherwise_says_what_the_lead_can_do(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        let folder = words(f, lead.files, Kind::Folder);
        let folder = folder.parent().ok_or("a folder")?;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000))?;
        let (helper, _) = helper(f, &lead.token, "c-1").await?;
        let failed = until("a helper that failed", async || {
            Ok(member_state(f, helper).await? == "failed")
        })
        .await;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755))?;
        failed?;
        let told = told(f, lead.id).await?;
        assert!(
            matches!(&told[..], [text] if text.ends_with(
                "couldn't start: the copy of the lead task's files couldn't be made; start it again, or on the lead's own files."
            )),
            "{told:?}"
        );
        Ok(())
    }))
    .await
}

/// The helper started 25 minutes ago fails, its copy in `state` since `since` minutes. A pass of the sweep that was sending
/// its first turn in the very moment that turn was taken away stores it again: then it is taken away once more.
async fn fails_when(f: &Fixture, helper: (Uuid, Uuid), copy: (&str, i32)) -> TestResult {
    long_ago(f, helper, 25, copy).await?;
    until("a helper that failed", async || {
        match member_state(f, helper.0).await?.as_str() {
            "failed" => return Ok(true),
            "starting" => {}
            _ => as_if_never_sent(f, helper, 25, copy).await?,
        }
        Ok(false)
    })
    .await
}

/// As if `helper` had been started `minutes` ago and its first turn never stored, its copy in `state` since `since`
/// minutes.
async fn long_ago(
    f: &Fixture,
    (helper, copy): (Uuid, Uuid),
    minutes: i32,
    (state, since): (&str, i32),
) -> TestResult {
    until("a first turn", async || {
        Ok(first_turns(f, helper).await? == 1 && member_state(f, helper).await? != "starting")
    })
    .await?;
    as_if_never_sent(f, (helper, copy), minutes, (state, since)).await
}

async fn as_if_never_sent(
    f: &Fixture,
    (helper, copy): (Uuid, Uuid),
    minutes: i32,
    (state, since): (&str, i32),
) -> TestResult {
    let mut transaction = f.pool.begin().await?;
    sqlx::query("DELETE FROM idempotency WHERE conversation_id = $1")
        .bind(helper)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "UPDATE workspaces SET state = $2, updated_at = CURRENT_TIMESTAMP - make_interval(mins => $3) WHERE id = $1",
    )
    .bind(copy)
    .bind(state)
    .bind(since)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "UPDATE agent_team_members SET state = 'starting', \
         created_at = CURRENT_TIMESTAMP - make_interval(mins => $2) WHERE conversation_id = $1",
    )
    .bind(helper)
    .bind(minutes)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
}

// TEST: GW-I-669
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_669_a_helper_isnt_failed_while_its_copy_waits_or_is_made(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        let look = helper(f, &lead.token, "c-1").await?;
        long_ago(f, look, 0, ("ready", 0)).await?;
        let side = side_pool(f).await?;
        let holder = hold_outcomes(f, &side).await?;
        let making = helper(f, &lead.token, "c-2").await?;
        let waiting = helper(f, &lead.token, "c-3").await?;
        until("the copy that goes", async || {
            Ok(begun(f, &[making.1], Kind::Folder)[0])
        })
        .await?;
        // A pass of the sweep has looked at them once it has sent the other, whose copy is ready, its turn.
        started_long_ago(f, &[making.0, waiting.0]).await?;
        sqlx::query("DELETE FROM idempotency WHERE conversation_id = $1")
            .bind(look.0)
            .execute(&f.pool)
            .await?;
        sqlx::query("UPDATE agent_team_members SET state = 'starting' WHERE conversation_id = $1")
            .bind(look.0)
            .execute(&f.pool)
            .await?;
        until("a pass of the sweep", async || {
            Ok(first_turns(f, look.0).await? == 1)
        })
        .await?;
        tokio::time::sleep(SETTLES).await;
        for (which, helper) in [("made", making), ("waiting", waiting)] {
            assert_eq!(member_state(f, helper.0).await?, "starting", "{which}");
        }
        assert!(told(f, lead.id).await?.is_empty());
        // The copies end now, twenty-five minutes after the start: each helper gets its turn, not a failure.
        let_go(holder).await?;
        for helper in [making, waiting] {
            until("its first turn", async || {
                Ok(first_turns(f, helper.0).await? == 1)
            })
            .await?;
            assert_ne!(member_state(f, helper.0).await?, "failed");
        }
        assert!(told(f, lead.id).await?.is_empty());
        Ok(())
    }))
    .await
}

/// As if `helpers` had been started twenty-five minutes ago.
async fn started_long_ago(f: &Fixture, helpers: &[Uuid]) -> TestResult {
    sqlx::query(
        "UPDATE agent_team_members SET created_at = CURRENT_TIMESTAMP - interval '25 minutes' WHERE conversation_id = ANY($1)",
    )
    .bind(helpers)
    .execute(&f.pool)
    .await?;
    Ok(())
}

// TEST: GW-I-669
/// A copy that this server neither makes nor has in its line never ends: its helper doesn't wait for it for good.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_669_a_helper_whose_copy_nobody_makes_fails_after_ten_minutes(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        let lost = helper(f, &lead.token, "c-1").await?;
        fails_when(f, lost, ("forking", 25)).await?;
        assert_eq!(states(f, &[lost.1]).await?, ["failed"]);
        let told = told(f, lead.id).await?;
        assert!(
            matches!(&told[..], [text] if text.contains("the copy of the lead task's files couldn't be made")),
            "{told:?}"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-669
/// The limit itself stays: ten minutes with the copy there and no turn stored end the wait.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_669_a_helper_whose_copy_is_there_and_whose_turn_never_came_fails_after_ten_minutes(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        let stuck = helper(f, &lead.token, "c-1").await?;
        fails_when(f, stuck, ("ready", 11)).await?;
        let told = told(f, lead.id).await?;
        assert!(
            matches!(&told[..], [text] if text.contains("its brief couldn't reach it within 10 minutes")),
            "{told:?}"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-696
/// The store is away for two tries when a copy ends, a good one and one that is too large: its outcome is stored after all.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_696_a_copys_outcome_is_stored_once_the_store_is_back(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let good = workspace(f, &cookie, Kind::Folder).await?;
        let large = workspace(f, &cookie, Kind::Folder).await?;
        sqlx::query("UPDATE workspaces SET quota_bytes = 1 WHERE id = $1")
            .bind(large)
            .execute(&f.pool)
            .await?;
        // A sequence keeps its count when the transaction that asked it fails.
        for statement in [
            "CREATE SEQUENCE outcome_tries",
            "CREATE FUNCTION store_away() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN IF nextval('outcome_tries') <= 2 THEN RAISE EXCEPTION 'away'; END IF; RETURN NEW; END $$",
            "CREATE TRIGGER store_away BEFORE UPDATE OF state ON workspaces FOR EACH ROW \
             WHEN (OLD.state = 'forking') EXECUTE FUNCTION store_away()",
        ] {
            sqlx::query(statement).execute(&f.pool).await?;
        }
        for (source, ends) in [(good, "ready"), (large, "failed")] {
            sqlx::query("ALTER SEQUENCE outcome_tries RESTART")
                .execute(&f.pool)
                .await?;
            let copy = copy(f, &cookie, source).await?;
            until(ends, async || Ok(states(f, &[copy]).await? == [ends])).await?;
            let tries: i64 = sqlx::query_scalar("SELECT last_value FROM outcome_tries")
                .fetch_one(&f.pool)
                .await?;
            assert_eq!(tries, 3, "control: two tries failed");
        }
        Ok(())
    })
    .await
}

/// `folder` with something in it that nobody can remove, until [`removable`].
fn stuck(folder: &std::path::Path) -> TestResult {
    let inner = folder.join("stuck");
    std::fs::create_dir_all(&inner)?;
    std::fs::write(inner.join("part"), "half")?;
    std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o500))?;
    Ok(())
}

fn removable(folder: &std::path::Path) -> TestResult {
    std::fs::set_permissions(folder.join("stuck"), std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

// TEST: GW-I-696
/// What a failed copy leaves can't be removed: it has failed all the same, and the next copy goes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_696_a_copy_has_failed_also_when_what_it_leaves_cant_be_removed(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let good = workspace(f, &cookie, Kind::Folder).await?;
        let large = workspace(f, &cookie, Kind::Folder).await?;
        sqlx::query("UPDATE workspaces SET quota_bytes = 1 WHERE id = $1")
            .bind(large)
            .execute(&f.pool)
            .await?;
        let side = side_pool(f).await?;
        let holder = hold_outcomes(f, &side).await?;
        let first = copy(f, &cookie, good).await?;
        let fails = copy(f, &cookie, large).await?;
        let last = copy(f, &cookie, good).await?;
        let left = words(f, fails, Kind::Folder);
        let left = left.parent().ok_or("a folder")?;
        stuck(left)?;
        let_go(holder).await?;
        let ended = until("every outcome", async || {
            Ok(states(f, &[first, fails, last]).await? == ["ready", "failed", "ready"])
        })
        .await;
        removable(left)?;
        ended
    })
    .await
}

// TEST: GW-I-696
/// The copy can't even begin, after the start was answered for: the lead is told, and doesn't wait for good.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_696_a_helper_whose_copy_cant_begin_fails_and_its_lead_is_told(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let lead = lead(f).await?;
        let all = f.config_storage_root().join("workspaces");
        std::fs::set_permissions(&all, std::fs::Permissions::from_mode(0o500))?;
        let started = helper(f, &lead.token, "c-1").await;
        std::fs::set_permissions(&all, std::fs::Permissions::from_mode(0o700))?;
        let (helper, copy) = started?;
        until("a helper that failed", async || {
            Ok(member_state(f, helper).await? == "failed")
        })
        .await?;
        assert_eq!(states(f, &[copy]).await?, ["failed"]);
        assert_eq!(told(f, lead.id).await?.len(), 1);
        Ok(())
    }))
    .await
}

// TEST: GW-I-697
/// A server that was ended while it made copies starts again, also when what one of them left can't be removed.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_697_a_start_isnt_ended_by_a_partial_copy_that_cant_be_removed(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_restarting_with(pool, None, "", async |f| {
        let (_, cookie) = f.admin().await?;
        let mut cut = Vec::new();
        for _ in 0..3 {
            cut.push(workspace(f, &cookie, Kind::Folder).await?);
        }
        sqlx::query("UPDATE workspaces SET state = 'forking' WHERE id = ANY($1)")
            .bind(&cut)
            .execute(&f.pool)
            .await?;
        let left: Vec<PathBuf> = cut
            .iter()
            .map(|id| words(f, *id, Kind::Folder).with_file_name(""))
            .collect();
        stuck(&left[1])?;
        let again = f.restart().await;
        removable(&left[1])?;
        again?;
        assert_eq!(states(f, &cut).await?, ["failed"; 3]);
        until("the files of the others gone", async || {
            let there = begun(f, &cut, Kind::Folder);
            Ok(!there[0] && !there[2])
        })
        .await
    }))
    .await
}
