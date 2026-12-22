//! Password reset links (ADR-0043): an administrator, or the host, makes a single-use, expiring link for an existing
//! account, as an invitation is made for a new one. Only the token's SHA-256 is stored; the link is answered once and is
//! never listed, logged or audited. A new link revokes the person's live one in the same transaction.
use super::{Role, SessionAuthz, User, policy, token};
use crate::{GatewayError, app::State, request::ApiJson, settings::Change};
use axum::{
    Json,
    extract::{ConnectInfo, Path, State as AppState},
    http::StatusCode,
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lookup {
    token: SecretString,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Accept {
    token: SecretString,
    new_password: SecretString,
}

#[derive(Serialize)]
pub(crate) struct ResetFor {
    email: String,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: time::OffsetDateTime,
}

#[derive(Serialize)]
pub(crate) struct Made {
    /// Shown once: `<public origin>/reset/<token>`.
    link: String,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: time::OffsetDateTime,
}

fn admin(user: &User) -> Result<(), GatewayError> {
    if user.role == Role::Admin {
        Ok(())
    } else {
        Err(GatewayError::Forbidden("administrator role is required"))
    }
}

/// The page a token opens, on the installation's public origin.
pub(super) fn link(state_origin: &url::Url, token: &str) -> String {
    format!(
        "{}/reset/{token}",
        state_origin.as_str().trim_end_matches('/')
    )
}

/// Makes a live link for the enabled account `person`, revoking any live one, and audits it in the same transaction:
/// by `maker` (an administrator), or as the gateway's own when `maker` is `None` (the host).
///
/// # Errors
/// `404` for no such account, `409 account_disabled` for a disabled one, `403` for a maker who is no enabled
/// administrator any more, or a store failure.
pub(super) async fn make(
    pool: &sqlx::PgPool,
    hours: u32,
    person: uuid::Uuid,
    maker: Option<uuid::Uuid>,
) -> Result<(secrecy::SecretString, time::OffsetDateTime), GatewayError> {
    let hours = i32::try_from(hours)
        .map_err(|_| GatewayError::Configuration("reset link lifetime is too large"))?;
    let secret = token::mint_url_safe()?;
    let hash = token::digest(secret.expose_secret());
    let mut transaction = pool.begin().await?;
    // The account's row lock orders two links made at once, and a disable, around this one. The maker's is taken with it,
    // before any link's and in the order of `users::change` (administrators first, by id): one who is switched off in the
    // same instant either finds this link to revoke, or is found gone here (GW-I-464).
    let people = sqlx::query!(
        "SELECT id, role = 'admin' AS \"admin!\", disabled_at IS NOT NULL AS \"disabled!\" FROM users \
         WHERE id = $1 OR id = $2 ORDER BY (role = 'admin' AND disabled_at IS NULL) DESC, id FOR UPDATE",
        person,
        maker
    )
    .fetch_all(&mut *transaction)
    .await?;
    if let Some(maker) = maker
        && !people
            .iter()
            .any(|one| one.id == maker && one.admin && !one.disabled)
    {
        return Err(GatewayError::Forbidden("administrator role is required"));
    }
    let account = people
        .iter()
        .find(|one| one.id == person)
        .ok_or(GatewayError::NotFound)?;
    if account.disabled {
        return Err(GatewayError::Conflict("account_disabled"));
    }
    revoke_live(&mut transaction, person).await?;
    let expires_at = sqlx::query_scalar!(
        "INSERT INTO password_resets (id, user_id, token_hash, created_by, expires_at) \
         VALUES ($1, $2, $3, $4, CURRENT_TIMESTAMP + make_interval(hours => $5)) RETURNING expires_at",
        uuid::Uuid::now_v7(),
        person,
        hash,
        maker,
        hours
    )
    .fetch_one(&mut *transaction)
    .await?;
    audit(&mut transaction, maker, person, "create").await?;
    transaction.commit().await?;
    Ok((secret, expires_at))
}

/// Revokes `person`'s live reset link, if any, inside the caller's transaction (which holds the account's row):
/// a new link, a disable and every other change of the password end it. Answers whether one was live.
///
/// # Errors
/// A store failure.
pub(crate) async fn revoke_live(
    connection: &mut sqlx::PgConnection,
    person: uuid::Uuid,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query!(
        "UPDATE password_resets SET revoked_at = CURRENT_TIMESTAMP WHERE user_id = $1 AND used_at IS NULL AND revoked_at IS NULL",
        person
    )
    .execute(connection)
    .await?
    .rows_affected()
        > 0)
}

/// Revokes for good every live link that `maker` made for others, inside the caller's transaction, which holds the
/// maker's row: they are no enabled administrator, or weren't one until now (GW-I-464).
///
/// # Errors
/// A store failure.
pub(crate) async fn revoke_made_by(
    connection: &mut sqlx::PgConnection,
    maker: uuid::Uuid,
) -> Result<(), GatewayError> {
    sqlx::query!(
        "UPDATE password_resets SET revoked_at = CURRENT_TIMESTAMP WHERE created_by = $1 AND used_at IS NULL AND revoked_at IS NULL",
        maker
    )
    .execute(connection)
    .await?;
    Ok(())
}

/// An account row about `person`'s reset links, by `maker`, or the gateway's own without one.
async fn audit(
    connection: &mut sqlx::PgConnection,
    maker: Option<uuid::Uuid>,
    person: uuid::Uuid,
    action: &'static str,
) -> Result<(), GatewayError> {
    let item = person.to_string();
    match maker {
        Some(actor) => {
            crate::settings::audit(
                connection,
                &Change {
                    area: "account",
                    actor: Some(actor),
                    item: &item,
                    action,
                    before: None,
                    after: None,
                    value_changed: false,
                },
            )
            .await
        }
        None => crate::settings::audit_system(connection, "account", &item, action).await,
    }
}

/// `POST /api/v1/users/{id}/password-reset` (administrator, session): a new link for another enabled account,
/// answered once.
///
/// # Errors
/// Not an administrator, `409 own_account` for the caller's own account, `404`, `409 account_disabled`, or a store
/// failure.
pub(crate) async fn create(
    AppState(state): AppState<Arc<State>>,
    SessionAuthz(user): SessionAuthz,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Made>), GatewayError> {
    admin(&user)?;
    let person = super::path_id(&id)?;
    if person == user.id {
        return Err(GatewayError::OwnAccount);
    }
    let (secret, expires_at) = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        make(
            &state.pool,
            state.config.limits.reset_hours,
            person,
            Some(user.id),
        ),
    )
    .await?;
    tracing::info!(user_id = %user.id, target_id = %person, "password reset link made");
    Ok((
        StatusCode::CREATED,
        Json(Made {
            link: link(&state.config.public_origin, secret.expose_secret()),
            expires_at,
        }),
    ))
}

/// `DELETE /api/v1/users/{id}/password-reset` (administrator, session): revokes the person's live link.
///
/// # Errors
/// Not an administrator, `404` when the person has no live link, or a store failure.
pub(crate) async fn revoke(
    AppState(state): AppState<Arc<State>>,
    SessionAuthz(user): SessionAuthz,
    Path(id): Path<String>,
) -> Result<StatusCode, GatewayError> {
    admin(&user)?;
    let person = super::path_id(&id)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        let revoked = sqlx::query_scalar!(
            "UPDATE password_resets SET revoked_at = CURRENT_TIMESTAMP \
             WHERE user_id = $1 AND used_at IS NULL AND revoked_at IS NULL RETURNING id",
            person
        )
        .fetch_optional(&mut *transaction)
        .await?;
        if revoked.is_none() {
            return Err(GatewayError::NotFound);
        }
        audit(&mut transaction, Some(user.id), person, "delete").await?;
        transaction.commit().await?;
        Ok(())
    })
    .await?;
    tracing::info!(user_id = %user.id, target_id = %person, "password reset link revoked");
    Ok(StatusCode::NO_CONTENT)
}

/// A presented reset token, hashed; malformed input is just another unusable link.
fn hashed(secret: &SecretString) -> Result<Vec<u8>, GatewayError> {
    let value = secret.expose_secret();
    if value.is_empty() || value.len() > 128 {
        return Err(GatewayError::ResetInvalid);
    }
    Ok(token::digest(value))
}

/// `POST /api/v1/password-resets/lookup` (public, login-limited): which account a usable link is for.
///
/// # Errors
/// `400 reset_invalid` for any unusable token (unknown, used, expired, revoked, its account disabled since, or its maker
/// no enabled administrator any more); `429` from the login limiter.
pub(crate) async fn lookup(
    AppState(state): AppState<Arc<State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ApiJson(body): ApiJson<Lookup>,
) -> Result<Json<ResetFor>, GatewayError> {
    state
        .login_rate
        .check(peer.ip(), tokio::time::Instant::now())?;
    let hash = hashed(&body.token)?;
    let found = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_as!(
            ResetFor,
            "SELECT u.email::text AS \"email!\", r.expires_at FROM password_resets r JOIN users u ON u.id = r.user_id \
             WHERE r.token_hash = $1 AND r.used_at IS NULL AND r.revoked_at IS NULL AND r.expires_at > CURRENT_TIMESTAMP \
             AND u.disabled_at IS NULL AND (r.created_by IS NULL OR EXISTS (SELECT 1 FROM users m \
               WHERE m.id = r.created_by AND m.role = 'admin' AND m.disabled_at IS NULL))",
            hash
        )
        .fetch_optional(&state.pool)
        .await?)
    })
    .await?;
    found.map(Json).ok_or(GatewayError::ResetInvalid)
}

/// `POST /api/v1/password-resets/accept` (public, login-limited): sets the account's new password. The password rules
/// are checked against the account's email before the link is used, so a weak one can be tried again. Then one
/// transaction claims the link (only one of two accepts wins), checks the account is still enabled, replaces the hash,
/// ends every session of the person and audits a `replace` by the person naming the link's maker. Nobody is signed
/// in; personal API tokens keep working, as after the person's own change.
///
/// # Errors
/// `400 reset_invalid`, `400` naming `new_password` for a weak password, `429` from the login limiter, or a store
/// failure.
pub(crate) async fn accept(
    AppState(state): AppState<Arc<State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ApiJson(body): ApiJson<Accept>,
) -> Result<StatusCode, GatewayError> {
    state
        .login_rate
        .check(peer.ip(), tokio::time::Instant::now())?;
    let hash = hashed(&body.token)?;
    let email = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT u.email::text AS \"email!\" FROM password_resets r JOIN users u ON u.id = r.user_id \
             WHERE r.token_hash = $1 AND r.used_at IS NULL AND r.revoked_at IS NULL AND r.expires_at > CURRENT_TIMESTAMP \
             AND u.disabled_at IS NULL AND (r.created_by IS NULL OR EXISTS (SELECT 1 FROM users m \
               WHERE m.id = r.created_by AND m.role = 'admin' AND m.disabled_at IS NULL))",
            hash
        )
        .fetch_optional(&state.pool)
        .await?)
    })
    .await?
    .ok_or(GatewayError::ResetInvalid)?;
    policy::validate_password(body.new_password.expose_secret(), &email).map_err(|_| {
        GatewayError::Invalid {
            field: "new_password",
            reason: crate::InvalidReason::PasswordWeak,
        }
    })?;
    let password_hash = state.passwords.hash(body.new_password).await?;
    let person = set_password(&state, &hash, password_hash).await?;
    tracing::info!(user_id = %person, "password reset with a link; sessions ended");
    Ok(StatusCode::NO_CONTENT)
}

/// Sets the password of the link's person, claims the link, ends their sessions, keeps their reset notice and audits
/// it, in one transaction; answers whose it was.
async fn set_password(
    state: &State,
    hash: &[u8],
    password_hash: String,
) -> Result<uuid::Uuid, GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        // The account's row first, then the link's, as making a link and a disable take them: an accept and a new
        // link for the same person wait for each other instead of ending as a deadlock.
        let person = sqlx::query_scalar!(
            "SELECT user_id FROM password_resets WHERE token_hash = $1",
            hash
        )
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(GatewayError::ResetInvalid)?;
        let enabled = sqlx::query_scalar!(
            "SELECT disabled_at IS NULL AS \"enabled!\" FROM users WHERE id = $1 FOR UPDATE",
            person
        )
        .fetch_one(&mut *transaction)
        .await?;
        if !enabled {
            return Err(GatewayError::ResetInvalid);
        }
        let claimed = sqlx::query!(
            "UPDATE password_resets SET used_at = CURRENT_TIMESTAMP \
             WHERE token_hash = $1 AND user_id = $2 AND used_at IS NULL AND revoked_at IS NULL \
             AND expires_at > CURRENT_TIMESTAMP RETURNING user_id, created_by",
            hash,
            person
        )
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(GatewayError::ResetInvalid)?;
        // The person's one-time notice and last reset (ADR-0043, Web): when, and the maker's email as it is now (none
        // for the host); the notice is unread again.
        sqlx::query!(
            "UPDATE users SET password_hash = $2, updated_at = CURRENT_TIMESTAMP, \
             reset_notice_used_at = CURRENT_TIMESTAMP, reset_notice_read = false, \
             reset_notice_maker_email = (SELECT email::text FROM users WHERE id = $3) WHERE id = $1",
            claimed.user_id,
            password_hash,
            claimed.created_by
        )
        .execute(&mut *transaction)
        .await?;
        sqlx::query!("DELETE FROM sessions WHERE user_id = $1", claimed.user_id)
            .execute(&mut *transaction)
            .await?;
        let maker = claimed
            .created_by
            .map_or_else(|| "host".to_owned(), |maker| maker.to_string());
        crate::settings::audit_user(
            &mut transaction,
            claimed.user_id,
            "account",
            &format!("password_reset:{maker}"),
            "replace",
        )
        .await?;
        transaction.commit().await?;
        Ok(claimed.user_id)
    })
    .await
}
