//! GW-I-462: an invitation is worth no more than the administrator who made it. Once that person is switched off, or is
//! an administrator no longer, their open invitations are revoked for good, and one that is still open (as an earlier
//! release left it) is refused when its link is used. Another administrator's invitations, and accounts already made,
//! stay.
//!
//! The login limiter counts each sign-in, lookup and accept from one address (10 a minute), so each test stays under it.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use same_instant::{hold_sign_ins, until_done_or_waiting, until_waiting};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::atomic::{AtomicBool, Ordering};
use support::{Fixture, TestResult, call};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PASSWORD: &str = "invited-password-correct-horse";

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

struct Invitation {
    id: String,
    email: String,
    token: String,
}

async fn invite(f: &Fixture, cookie: &str, email: &str, role: &str) -> Result<Invitation> {
    let body = json!({"email": email, "role": role});
    let (status, made) = call(
        f,
        Method::POST,
        "/api/v1/invitations",
        cookie,
        (Some(body), None),
    )
    .await?;
    assert_eq!(status, 201, "{}", made["error"]);
    Ok(Invitation {
        id: made["id"].as_str().ok_or("id")?.to_owned(),
        email: email.to_owned(),
        token: made["token"].as_str().ok_or("token")?.to_owned(),
    })
}

/// The answer to a request without a session: its status and error code.
async fn answer(f: &Fixture, path: &str, body: &Value) -> Result<(u16, String)> {
    let response = f.post(path, body).await?;
    let status = response.status().as_u16();
    let body: Value = response.json().await?;
    let code = body["error"]["code"].as_str().unwrap_or_default();
    Ok((status, code.to_owned()))
}

async fn lookup(f: &Fixture, invitation: &Invitation) -> Result<(u16, String)> {
    let body = json!({"token": invitation.token});
    answer(f, "/api/v1/invitations/lookup", &body).await
}

async fn accept(f: &Fixture, invitation: &Invitation) -> Result<(u16, String)> {
    let body = json!({"token": invitation.token, "password": PASSWORD});
    answer(f, "/api/v1/invitations/accept", &body).await
}

/// The invitation's status in the administrators' list.
async fn listed(f: &Fixture, cookie: &str, invitation: &Invitation) -> Result<String> {
    let path = "/api/v1/invitations";
    let (status, list) = call(f, Method::GET, path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{}", list["error"]);
    let row = list["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .find(|row| row["id"] == invitation.id.as_str())
        .ok_or("the invitation isn't listed")?;
    Ok(row["status"].as_str().ok_or("status")?.to_owned())
}

async fn has_account(f: &Fixture, email: &str) -> Result<bool> {
    let sql = "SELECT EXISTS(SELECT 1 FROM users WHERE email = $1::text::citext)";
    Ok(sqlx::query_scalar(sql)
        .bind(email)
        .fetch_one(&f.pool)
        .await?)
}

/// What an invitation that should be dead still does: it shows whom it's for, or makes an account.
async fn still_works(f: &Fixture, invitation: &Invitation) -> Result<Vec<String>> {
    let refused = (400, "invitation_invalid".to_owned());
    let email = &invitation.email;
    let mut wrong = Vec::new();
    let shown = lookup(f, invitation).await?;
    if shown != refused {
        wrong.push(format!("{email}: the link's page answered {shown:?}"));
    }
    let accepted = accept(f, invitation).await?;
    if accepted != refused {
        wrong.push(format!("{email}: accepting it answered {accepted:?}"));
    }
    if has_account(f, email).await? {
        wrong.push(format!("{email}: an account was made"));
    }
    Ok(wrong)
}

fn nothing_wrong(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "after the administrator who invited them was gone: {wrong:#?}"
    );
}

async fn dead_for_good(pool: PgPool, gone: Gone) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let invitations = [
            invite(f, &omars, "second-address@example.invalid", "admin").await?,
            invite(f, &omars, "new-colleague@example.invalid", "member").await?,
        ];
        change(f, &admin, omar, gone.change()).await?;

        let mut wrong = Vec::new();
        for invitation in &invitations {
            let status = listed(f, &admin, invitation).await?;
            if status != "revoked" {
                wrong.push(format!("{}: listed as {status}", invitation.email));
            }
            wrong.extend(still_works(f, invitation).await?);
        }
        // An administrator again, they invite again: nothing old comes back.
        change(f, &admin, omar, gone.back()).await?;
        for invitation in &invitations {
            let shown = lookup(f, invitation).await?;
            if shown != (400, "invitation_invalid".to_owned()) {
                let email = &invitation.email;
                wrong.push(format!("{email}: back again, the link answered {shown:?}"));
            }
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_switched_off_their_invitations_are_dead_for_good(pool: PgPool) -> TestResult {
    dead_for_good(pool, Gone::SwitchedOff).await
}

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_made_a_member_their_invitations_are_dead_for_good(pool: PgPool) -> TestResult {
    dead_for_good(pool, Gone::MadeAMember).await
}

// TEST: GW-I-462
/// An earlier release switched a person off, or made them a member, and left their invitations open.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_one_left_open_by_an_earlier_release_is_refused(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let mut wrong = Vec::new();
        for (maker, invited, sql) in [
            (
                "omar@example.invalid",
                "maker-switched-off@example.invalid",
                "UPDATE users SET disabled_at = CURRENT_TIMESTAMP WHERE id = $1",
            ),
            (
                "pia@example.invalid",
                "maker-a-member@example.invalid",
                "UPDATE users SET role = 'member' WHERE id = $1",
            ),
        ] {
            let (id, cookie) = administrator(f, &admin, maker).await?;
            let invitation = invite(f, &cookie, invited, "admin").await?;
            sqlx::query(sql).bind(id).execute(&f.pool).await?;
            wrong.extend(still_works(f, &invitation).await?);
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-462
/// The link was still good when it was used, and the account is being made while the administrator is being switched off.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_accepting_while_they_are_switched_off_makes_no_account(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let invitation = invite(f, &omars, "second-address@example.invalid", "admin").await?;
        let held = hold_sign_ins(&f.pool, omar).await?;
        let accepted_meanwhile = async {
            until_waiting(&f.pool, 1).await?;
            accept(f, &invitation).await
        };
        let release = async {
            // Both wait now: switching Omar off for the sign-ins, the new account for Omar's row.
            until_waiting(&f.pool, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (changed, accepted, release) = tokio::join!(
            change(f, &admin, omar, Gone::SwitchedOff.change()),
            accepted_meanwhile,
            release
        );
        release?;
        changed?;
        let mut wrong = Vec::new();
        let accepted = accepted?;
        if accepted != (400, "invitation_invalid".to_owned()) {
            wrong.push(format!("accepting it answered {accepted:?}"));
        }
        if has_account(f, &invitation.email).await? {
            wrong.push("an account was made".into());
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-462
/// They ask for one more invitation while they are being switched off: left open, it would work again once they are back.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_inviting_while_they_are_switched_off_makes_no_invitation(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        // Omar's last activity is written now, so the request below waits for his row where it stores the invitation.
        invite(f, &omars, "before@example.invalid", "member").await?;
        let held = hold_sign_ins(&f.pool, omar).await?;
        let invited_meanwhile = async {
            until_waiting(&f.pool, 1).await?;
            let body = json!({"email": "second-address@example.invalid", "role": "admin"});
            let path = "/api/v1/invitations";
            call(f, Method::POST, path, &omars, (Some(body), None)).await
        };
        let release = async {
            until_waiting(&f.pool, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (changed, invited, release) = tokio::join!(
            change(f, &admin, omar, Gone::SwitchedOff.change()),
            invited_meanwhile,
            release
        );
        release?;
        changed?;
        let mut wrong = Vec::new();
        let (status, _) = invited?;
        if status != 403 {
            wrong.push(format!("asking for one more answered {status}"));
        }
        let open: Vec<String> = sqlx::query_scalar(
            "SELECT email::text FROM invitations WHERE created_by = $1 AND accepted_at IS NULL AND revoked_at IS NULL",
        )
        .bind(omar)
        .fetch_all(&f.pool)
        .await?;
        if !open.is_empty() {
            wrong.push(format!("still open: {open:?}"));
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_nobody_else_s_invitation_is_touched(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let used = invite(f, &omars, "accepted-before@example.invalid", "member").await?;
        let others = invite(f, &admin, "from-the-other@example.invalid", "admin").await?;
        let open = invite(f, &omars, "still-open@example.invalid", "member").await?;
        assert_eq!(accept(f, &used).await?.0, 201);

        // Said again, what they already are takes nothing away.
        for same in [json!({"role": "admin"}), json!({"disabled": false})] {
            change(f, &admin, omar, same).await?;
        }
        assert_eq!(listed(f, &admin, &open).await?, "pending");
        assert_eq!(lookup(f, &open).await?.0, 200);

        change(f, &admin, omar, Gone::SwitchedOff.change()).await?;
        assert_eq!(listed(f, &admin, &used).await?, "accepted");
        let kept: bool = sqlx::query_scalar(
            "SELECT disabled_at IS NULL FROM users WHERE email = $1::text::citext",
        )
        .bind(&used.email)
        .fetch_one(&f.pool)
        .await?;
        assert!(kept, "the account made before stays on");
        assert_eq!(listed(f, &admin, &others).await?, "pending");
        assert_eq!(lookup(f, &others).await?.0, 200);
        assert_eq!(accept(f, &others).await?.0, 201);
        Ok(())
    })
    .await
}

/// An earlier release left Omar's invitation open: the row only. `gone` is how it left Omar.
async fn left_open(f: &Fixture, admin: &str, gone: &'static str) -> Result<(Uuid, Invitation)> {
    let (omar, omars) = administrator(f, admin, "omar@example.invalid").await?;
    let invitation = invite(f, &omars, "second-address@example.invalid", "admin").await?;
    // `gone` is one of this file's literals, never input.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE users SET {gone} WHERE id = $1"
    )))
    .bind(omar)
    .execute(&f.pool)
    .await?;
    Ok((omar, invitation))
}

/// Omar comes back in these steps, the last of which makes him an enabled administrator again, or doesn't. His old link
/// is dead after each.
async fn stays_dead(pool: PgPool, gone: &'static str, steps: &[Value]) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, invitation) = left_open(f, &admin, gone).await?;
        let mut wrong = Vec::new();
        let status = listed(f, &admin, &invitation).await?;
        if status != "revoked" {
            wrong.push(format!("listed as {status} before anyone changed Omar"));
        }
        for step in steps {
            change(f, &admin, omar, step.clone()).await?;
            let shown = lookup(f, &invitation).await?;
            if shown != (400, "invitation_invalid".to_owned()) {
                wrong.push(format!("after {step} the link answered {shown:?}"));
            }
        }
        wrong.extend(still_works(f, &invitation).await?);
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

const OFF_AND_A_MEMBER: &str = "role = 'member', disabled_at = CURRENT_TIMESTAMP";

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_a_left_one_stays_dead_once_its_maker_is_enabled_again(
    pool: PgPool,
) -> TestResult {
    let off = "disabled_at = CURRENT_TIMESTAMP";
    stays_dead(pool, off, &[json!({"disabled": false})]).await
}

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_a_left_one_stays_dead_enabled_first_and_an_administrator_last(
    pool: PgPool,
) -> TestResult {
    let steps = [json!({"disabled": false}), json!({"role": "admin"})];
    stays_dead(pool, OFF_AND_A_MEMBER, &steps).await
}

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_a_left_one_stays_dead_an_administrator_first_and_enabled_last(
    pool: PgPool,
) -> TestResult {
    let steps = [json!({"role": "admin"}), json!({"disabled": false})];
    stays_dead(pool, OFF_AND_A_MEMBER, &steps).await
}

// TEST: GW-I-462
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_a_left_one_stays_dead_once_its_maker_is_enabled_as_a_member(
    pool: PgPool,
) -> TestResult {
    stays_dead(pool, OFF_AND_A_MEMBER, &[json!({"disabled": false})]).await
}

// TEST: GW-I-462
/// The link of an invitation that an earlier release left open is used while its maker is being enabled again. The
/// change holds the maker's row and has not ended the invitation yet: the test holds that one's row.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_accepting_while_they_are_enabled_again_makes_no_account(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, invitation) = left_open(f, &admin, "disabled_at = CURRENT_TIMESTAMP").await?;
        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT id FROM invitations WHERE id = $1::uuid FOR UPDATE")
            .bind(&invitation.id)
            .execute(&mut *held)
            .await?;
        let enabled = AtomicBool::new(false);
        let enabling = async {
            let changed = change(f, &admin, omar, Gone::SwitchedOff.back()).await;
            enabled.store(true, Ordering::SeqCst);
            changed
        };
        // The link is used while enabling waits for the invitation's row, or once it has ended without waiting.
        let meanwhile = async {
            let settled = until_done_or_waiting(&f.pool, &enabled, 1).await;
            let waited = !enabled.load(Ordering::SeqCst) && until_waiting(&f.pool, 1).await.is_ok();
            // Enabling that didn't wait is over: the row is let go first, or accepting would wait for the test itself.
            let accepted = if waited {
                let accepted = accept(f, &invitation).await;
                held.rollback().await?;
                accepted
            } else {
                held.rollback().await?;
                accept(f, &invitation).await
            };
            settled?;
            Ok::<_, Box<dyn std::error::Error>>((waited, accepted?))
        };
        let (changed, meanwhile) = tokio::join!(enabling, meanwhile);
        changed?;
        let (waited, accepted) = meanwhile?;
        // First what the person sees, then that the race was played: green by luck would pass the first alone.
        let mut wrong = Vec::new();
        if accepted != (400, "invitation_invalid".to_owned()) {
            wrong.push(format!("accepting it meanwhile answered {accepted:?}"));
        }
        wrong.extend(still_works(f, &invitation).await?);
        nothing_wrong(&wrong);
        assert!(
            waited,
            "enabling them again ended without waiting for the invitation's row: the race wasn't played"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-462
/// The link was good when it was used. Before the account is stored its maker is switched off and enabled again, so only
/// the invitation's own row still says that it is dead.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_accepting_across_their_going_and_coming_back_makes_no_account(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let invitation = invite(f, &omars, "second-address@example.invalid", "admin").await?;
        // An account with the same address, never committed: storing the new one waits for it, before Omar's row.
        let mut held = f.pool.begin().await?;
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, role) VALUES ($1, $2::text::citext, 'fixture-hash', 'member')",
        )
        .bind(Uuid::now_v7())
        .bind(&invitation.email)
        .execute(&mut *held)
        .await?;
        let meanwhile = async {
            let waited = until_waiting(&f.pool, 1).await;
            let off = change(f, &admin, omar, Gone::SwitchedOff.change()).await;
            let back = change(f, &admin, omar, Gone::SwitchedOff.back()).await;
            held.rollback().await?;
            waited?;
            off?;
            back
        };
        let (accepted, meanwhile) = tokio::join!(accept(f, &invitation), meanwhile);
        meanwhile?;
        let mut wrong = Vec::new();
        let accepted = accepted?;
        if accepted != (400, "invitation_invalid".to_owned()) {
            wrong.push(format!("accepting it answered {accepted:?}"));
        }
        if has_account(f, &invitation.email).await? {
            wrong.push("an account was made".into());
        }
        nothing_wrong(&wrong);
        Ok(())
    })
    .await
}

// TEST: GW-I-462
/// An expired one can be sent again, so it goes on being listed as expired, not as revoked.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_462_an_expired_one_stays_listed_as_expired(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (omar, omars) = administrator(f, &admin, "omar@example.invalid").await?;
        let invitation = invite(f, &omars, "never-came@example.invalid", "member").await?;
        sqlx::query(
            "UPDATE invitations SET created_at = created_at - interval '8 days', \
             expires_at = CURRENT_TIMESTAMP - interval '1 day' WHERE id = $1::uuid",
        )
        .bind(&invitation.id)
        .execute(&f.pool)
        .await?;
        for body in [Gone::SwitchedOff.change(), Gone::SwitchedOff.back()] {
            change(f, &admin, omar, body).await?;
            assert_eq!(listed(f, &admin, &invitation).await?, "expired");
            assert_eq!(lookup(f, &invitation).await?.0, 400);
        }
        Ok(())
    })
    .await
}
