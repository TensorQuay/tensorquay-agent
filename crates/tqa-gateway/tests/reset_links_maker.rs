//! GW-I-464 (ADR-0043): a password reset link is worth no more than the administrator who made it. Once that person is
//! switched off, or is an administrator no longer, the links they made are revoked for good, and one that is still open
//! is refused when it is used. A link made on the server has no maker and stays good, as do other administrators' links.
//!
//! The login limiter counts each sign-in, lookup and accept from one address (10 a minute), so each test stays under it.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use same_instant::{hold_sign_ins, until_done_or_waiting, until_waiting};
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::atomic::{AtomicBool, Ordering};
use support::{Fixture, TestResult, call};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How an administrator stops being one.
#[derive(Clone, Copy)]
enum Gone {
    SwitchedOff,
    MadeAMember,
}

impl Gone {
    fn change(self) -> Value {
        match self {
            Self::SwitchedOff => json!({"disabled": true}),
            Self::MadeAMember => json!({"role": "member"}),
        }
    }
    fn back(self) -> Value {
        match self {
            Self::SwitchedOff => json!({"disabled": false}),
            Self::MadeAMember => json!({"role": "admin"}),
        }
    }
}

/// `admin` changes `person`, as Settings does.
async fn change(f: &Fixture, admin: &str, person: Uuid, body: Value) -> TestResult {
    let path = format!("/api/v1/users/{person}");
    let (status, answer) = call(f, Method::PATCH, &path, admin, (Some(body), None)).await?;
    assert_eq!(status, 200, "{answer}");
    Ok(())
}

/// A second administrator, signed in.
async fn administrator(f: &Fixture, admin: &str, email: &str) -> Result<(Uuid, String)> {
    let (user, cookie) = f.member(email).await?;
    change(f, admin, user.id, json!({"role": "admin"})).await?;
    Ok((user.id, cookie))
}

/// An account nobody signs in to here, so it costs none of the limiter's ten.
async fn account(f: &Fixture, email: &str, role: &str) -> Result<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, email, password_hash, role) \
         SELECT $1, $2::text::citext, password_hash, $3 FROM users ORDER BY created_at LIMIT 1",
    )
    .bind(id)
    .bind(email)
    .bind(role)
    .execute(&f.pool)
    .await?;
    Ok(id)
}

/// A reset link for `person`.
struct Link {
    person: Uuid,
    whose: &'static str,
    token: String,
}

fn token(f: &Fixture, link: &str) -> Result<String> {
    let origin = f.config().public_origin().as_str().trim_end_matches('/');
    Ok(link
        .strip_prefix(&format!("{origin}/reset/"))
        .ok_or("the link isn't the public origin's reset page")?
        .to_owned())
}

async fn make(f: &Fixture, cookie: &str, (whose, person): (&'static str, Uuid)) -> Result<Link> {
    let path = format!("/api/v1/users/{person}/password-reset");
    let (status, made) = call(f, Method::POST, &path, cookie, (None, None)).await?;
    assert_eq!(status, 201, "{}", made["error"]);
    Ok(Link {
        person,
        whose,
        token: token(f, made["link"].as_str().ok_or("link")?)?,
    })
}

async fn lookup(f: &Fixture, link: &Link) -> Result<(u16, String)> {
    let body = json!({"token": link.token});
    let response = f.post("/api/v1/password-resets/lookup", &body).await?;
    answer(response).await
}

async fn accept(f: &Fixture, link: &Link) -> Result<(u16, String)> {
    let password = format!("a new long passphrase {}", Uuid::now_v7().simple());
    let body = json!({"token": link.token, "new_password": password});
    let response = f.post("/api/v1/password-resets/accept", &body).await?;
    answer(response).await
}

/// An answer's status and error code.
async fn answer(response: reqwest::Response) -> Result<(u16, String)> {
    let status = response.status().as_u16();
    let body: Value = serde_json::from_str(&response.text().await?).unwrap_or_default();
    let code = body["error"]["code"].as_str().unwrap_or_default();
    Ok((status, code.to_owned()))
}

/// Until when the people list says a link is open for `person`; null for none.
async fn pending(f: &Fixture, cookie: &str, person: Uuid) -> Result<Value> {
    let (status, list) = call(f, Method::GET, "/api/v1/users", cookie, (None, None)).await?;
    assert_eq!(status, 200, "{}", list["error"]);
    let row = list["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .find(|row| row["id"] == person.to_string())
        .ok_or("the person isn't listed")?;
    Ok(row["reset_pending_until"].clone())
}

async fn password(f: &Fixture, person: Uuid) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
            .bind(person)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// What a link that should be dead still does: it shows whose it is, or sets the password.
async fn still_works(f: &Fixture, link: &Link) -> Result<Vec<String>> {
    let refused = (400, "reset_invalid".to_owned());
    let whose = link.whose;
    let before = password(f, link.person).await?;
    let mut wrong = Vec::new();
    let shown = lookup(f, link).await?;
    if shown != refused {
        wrong.push(format!("{whose}: the link's page answered {shown:?}"));
    }
    let accepted = accept(f, link).await?;
    if accepted != refused {
        wrong.push(format!("{whose}: using it answered {accepted:?}"));
    }
    if password(f, link.person).await? != before {
        wrong.push(format!("{whose}: the password was changed"));
    }
    Ok(wrong)
}

fn nothing_wrong(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "after the administrator who made the link was gone: {wrong:#?}"
    );
}

async fn dead_for_good(pool: PgPool, gone: Gone) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let ana = account(f, "ana@example.invalid", "member").await?;
        let bea = account(f, "bea@example.invalid", "admin").await?;
        let links = [
            make(f, &omars, ("a person", ana)).await?,
            make(f, &omars, ("another administrator", bea)).await?,
        ];
        change(f, &admin, omar, gone.change()).await?;

        let mut wrong = Vec::new();
        for link in &links {
            let until = pending(f, &admin, link.person).await?;
            if !until.is_null() {
                wrong.push(format!("{}: listed as open until {until}", link.whose));
            }
            wrong.extend(still_works(f, link).await?);
        }
        // An administrator again, they make a new one: nothing old comes back.
        change(f, &admin, omar, gone.back()).await?;
        for link in &links {
            let shown = lookup(f, link).await?;
            if shown != (400, "reset_invalid".to_owned()) {
                let whose = link.whose;
                wrong.push(format!("{whose}: back again, the link answered {shown:?}"));
            }
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-464
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_switched_off_their_links_are_dead_for_good(pool: PgPool) -> TestResult {
    dead_for_good(pool, Gone::SwitchedOff).await
}

// TEST: GW-I-464
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_made_a_member_their_links_are_dead_for_good(pool: PgPool) -> TestResult {
    dead_for_good(pool, Gone::MadeAMember).await
}

// TEST: GW-I-464
/// The link is checked when it is used too, whatever left it open.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_a_link_still_open_is_refused_once_its_maker_is_gone(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let mut wrong = Vec::new();
        for (maker, whose, sql) in [
            (
                "omar@example.invalid",
                "its maker switched off",
                "UPDATE users SET disabled_at = CURRENT_TIMESTAMP WHERE id = $1",
            ),
            (
                "pia@example.invalid",
                "its maker a member",
                "UPDATE users SET role = 'member' WHERE id = $1",
            ),
        ] {
            let (id, cookie) = administrator(f, &admin, maker).await?;
            let person = account(f, &format!("for-{maker}"), "admin").await?;
            let link = make(f, &cookie, (whose, person)).await?;
            sqlx::query(sql).bind(id).execute(&f.pool).await?;
            wrong.extend(still_works(f, &link).await?);
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-464
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_the_server_s_and_others_links_stay_good(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let ana = account(f, "ana@example.invalid", "member").await?;
        let bea = account(f, "bea@example.invalid", "admin").await?;
        let cy = account(f, "cy@example.invalid", "member").await?;
        let others = make(f, &admin, ("another administrator's link", ana)).await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        let made =
            tqa_gateway::reset_link_in(&f.pool, f.config(), "bea@example.invalid", &cancel).await?;
        let servers = Link {
            person: bea,
            whose: "the server's link",
            token: token(f, made.link.expose_secret())?,
        };
        let omars_open = make(f, &omars, ("Omar's link", cy)).await?;

        // Said again, what they already are takes nothing away.
        for same in [json!({"role": "admin"}), json!({"disabled": false})] {
            change(f, &admin, omar, same).await?;
        }
        assert_eq!(lookup(f, &omars_open).await?.0, 200);

        change(f, &admin, omar, Gone::SwitchedOff.change()).await?;
        for link in [&others, &servers] {
            assert!(
                pending(f, &admin, link.person).await?.is_string(),
                "{}",
                link.whose
            );
            let before = password(f, link.person).await?;
            assert_eq!(accept(f, link).await?.0, 204, "{}", link.whose);
            assert_ne!(password(f, link.person).await?, before, "{}", link.whose);
        }
        // Someone else makes a new link for Cy: it works.
        let again = make(f, &admin, ("a new link", cy)).await?;
        assert_eq!(accept(f, &again).await?.0, 204);
        Ok(())
    })
    .await
}

/// Asks for a link for `person`: the status and the answer.
async fn ask(f: &Fixture, cookie: &str, person: Uuid) -> Result<(u16, Value)> {
    let path = format!("/api/v1/users/{person}/password-reset");
    call(f, Method::POST, &path, cookie, (None, None)).await
}

/// How many links by `maker` are open in the database.
async fn open_by(f: &Fixture, maker: Uuid) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM password_resets WHERE created_by = $1 AND used_at IS NULL AND revoked_at IS NULL",
    )
    .bind(maker)
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-464
/// A link asked for as its maker is being switched off waits for that, and then isn't made.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_asked_for_while_they_are_switched_off_no_link_is_made(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let ana = account(f, "ana@example.invalid", "member").await?;
        let bea = account(f, "bea@example.invalid", "member").await?;
        // Omar's last activity is written now, so the request below waits for his row where it makes the link.
        make(f, &omars, ("before", bea)).await?;
        let held = hold_sign_ins(&f.pool, omar).await?;
        let asked_meanwhile = async {
            until_waiting(&f.pool, 1).await?;
            ask(f, &omars, ana).await
        };
        let release = async {
            until_waiting(&f.pool, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (changed, asked, release) = tokio::join!(
            change(f, &admin, omar, Gone::SwitchedOff.change()),
            asked_meanwhile,
            release
        );
        release?;
        changed?;
        let (status, _) = asked?;
        assert_eq!(
            (status, open_by(f, omar).await?),
            (403, 0),
            "the answer, and the links left open"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-464
/// A link used as its maker is being switched off changes no password.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_used_while_they_are_switched_off_it_changes_nothing(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let ana = account(f, "ana@example.invalid", "member").await?;
        let link = make(f, &omars, ("a person", ana)).await?;
        let before = password(f, ana).await?;
        let held = hold_sign_ins(&f.pool, omar).await?;
        let done = AtomicBool::new(false);
        let used_meanwhile = async {
            until_waiting(&f.pool, 1).await?;
            let used = accept(f, &link).await;
            done.store(true, Ordering::SeqCst);
            used
        };
        let release = async {
            until_waiting(&f.pool, 1).await?;
            until_done_or_waiting(&f.pool, &done, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (changed, used, release) = tokio::join!(
            change(f, &admin, omar, Gone::SwitchedOff.change()),
            used_meanwhile,
            release
        );
        release?;
        changed?;
        assert_eq!(used?, (400, "reset_invalid".to_owned()));
        assert_eq!(password(f, ana).await?, before, "the password was changed");
        Ok(())
    })
    .await
}

/// The maker makes `role`'s link anew as they are switched off: the new link has the old one's row, the switching off has
/// the maker's, and each wants the other's unless both take the people first and in one order.
async fn made_anew_never_deadlocks(pool: PgPool, role: &str) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let person = account(f, "ana@example.invalid", role).await?;
        make(f, &omars, ("the first", person)).await?;
        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT id FROM password_resets WHERE user_id = $1 FOR UPDATE")
            .bind(person)
            .execute(&mut *held)
            .await?;
        let done = AtomicBool::new(false);
        let switched_off = async {
            until_waiting(&f.pool, 1).await?;
            let path = format!("/api/v1/users/{omar}");
            let body = Some(Gone::SwitchedOff.change());
            let answer = call(f, Method::PATCH, &path, &admin, (body, None)).await;
            done.store(true, Ordering::SeqCst);
            answer
        };
        let release = async {
            until_waiting(&f.pool, 1).await?;
            until_done_or_waiting(&f.pool, &done, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (asked, changed, release) = tokio::join!(ask(f, &omars, person), switched_off, release);
        release?;
        let ((asked, _), (changed, answer)) = (asked?, changed?);
        assert_eq!((asked, changed), (201, 200), "{answer}");
        assert_eq!(open_by(f, omar).await?, 0, "links left open");
        Ok(())
    })
    .await
}

// TEST: GW-I-464
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_a_person_s_link_made_anew_then_never_deadlocks(pool: PgPool) -> TestResult {
    made_anew_never_deadlocks(pool, "member").await
}

// TEST: GW-I-464
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_464_an_administrator_s_link_made_anew_then_never_deadlocks(
    pool: PgPool,
) -> TestResult {
    made_anew_never_deadlocks(pool, "admin").await
}
