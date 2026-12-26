//! `tqa-gateway reset-password <email> [gateway.toml]` (decided on 21 Nov 2026): an administrator on the host sets a
//! person's password when no one can sign in to do it from the page, for example the only administrator who forgot
//! theirs. The new password comes on standard input, never on the command line (it would show in the process list
//! and the shell's history), and meets the same rules as a person's own change. The person's sessions end, and the
//! change is audited as the gateway's own, without the password. Personal API tokens are left as they are, as a
//! person's own change leaves them.
//!
//! `tqa-gateway reset-link <email> [gateway.toml]` (ADR-0043) makes a one-time reset link instead, so whoever helps
//! never chooses or sees the password: see [`reset_link`].
use super::{password::Passwords, policy};
use crate::{GatewayConfig, GatewayError, GatewaySecrets};
use secrecy::{ExposeSecret, SecretString};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

/// Sets the password of the active account `email` to `password`, ends its sessions and audits the change; answers the
/// account's email as stored.
///
/// # Errors
/// `user_not_found` for no active account with that email; `400` naming `new_password` when it is too weak; a storage
/// or connection failure.
pub async fn reset_password(
    config: &GatewayConfig,
    secrets: &GatewaySecrets,
    email: &str,
    password: SecretString,
    cancel: &CancellationToken,
) -> Result<String, GatewayError> {
    let pool = Box::pin(crate::db::connect(config, secrets, cancel)).await?;
    let reset = reset_password_in(&pool, config, email, password, cancel).await;
    pool.close().await;
    reset
}

/// [`reset_password`] on an open pool (the gateway's tests use their own database).
///
/// # Errors
/// As [`reset_password`].
pub async fn reset_password_in(
    pool: &sqlx::PgPool,
    config: &GatewayConfig,
    email: &str,
    password: SecretString,
    cancel: &CancellationToken,
) -> Result<String, GatewayError> {
    let account = crate::io::bounded(config.io_timeout(), cancel, async {
        Ok(sqlx::query!(
            "SELECT id, email::text AS \"email!\" FROM users WHERE email = $1::text::citext AND disabled_at IS NULL",
            email
        )
        .fetch_optional(pool)
        .await?)
    })
    .await?
    .ok_or(GatewayError::UserNotFound)?;
    policy::validate_password(password.expose_secret(), &account.email).map_err(|_| {
        GatewayError::Invalid {
            field: "new_password",
            reason: crate::InvalidReason::PasswordWeak,
        }
    })?;
    let tasks = TaskTracker::new();
    let hash = Passwords::new(config, tasks.clone(), cancel.clone())
        .hash(password)
        .await?;
    tasks.close();
    crate::io::bounded(config.io_timeout(), cancel, async {
        let mut transaction = pool.begin().await?;
        // A reset like a used link's, with no maker: the account's last reset, its notice unread again (GW-I-443).
        sqlx::query!(
            "UPDATE users SET password_hash = $2, updated_at = CURRENT_TIMESTAMP, \
             reset_notice_used_at = CURRENT_TIMESTAMP, reset_notice_read = false, reset_notice_maker_email = NULL \
             WHERE id = $1",
            account.id,
            hash
        )
        .execute(&mut *transaction)
        .await?;
        sqlx::query!("DELETE FROM sessions WHERE user_id = $1", account.id)
            .execute(&mut *transaction)
            .await?;
        // A live reset link stops working once the password is set another way (ADR-0043).
        super::resets::revoke_live(&mut transaction, account.id).await?;
        crate::settings::audit_system(
            &mut transaction,
            "account",
            &account.id.to_string(),
            "replace",
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    })
    .await?;
    tasks.wait().await;
    tracing::info!(user_id = %account.id, "password reset from the host; sessions ended");
    Ok(account.email)
}

/// A reset link made from the host (ADR-0043): the account's email as stored, and the link, shown once.
#[derive(Debug)]
pub struct ResetLink {
    /// The account's email as stored.
    pub email: String,
    /// `<public origin>/reset/<token>`.
    pub link: SecretString,
    /// When the link stops working.
    pub expires_at: time::OffsetDateTime,
}

/// `tqa-gateway reset-link <email> [gateway.toml]` (ADR-0043): a reset link for the account `email`, with no maker,
/// audited as the gateway's own; it revokes the account's live link. For the administrator who has forgotten their own
/// password, so it also serves their own account.
///
/// # Errors
/// `user_not_found` for no account with that email, `409 account_disabled` for a disabled one; a storage or connection
/// failure.
pub async fn reset_link(
    config: &GatewayConfig,
    secrets: &GatewaySecrets,
    email: &str,
    cancel: &CancellationToken,
) -> Result<ResetLink, GatewayError> {
    let pool = Box::pin(crate::db::connect(config, secrets, cancel)).await?;
    let made = reset_link_in(&pool, config, email, cancel).await;
    pool.close().await;
    made
}

/// The addresses of the administrators who can sign in, in order: `reset-link` names them when it can't make a link for
/// the address given, because whoever is locked out can't look them up in Settings. Whoever runs it controls the
/// server and its database already; no page and no API answer ever says them.
///
/// # Errors
/// A storage or connection failure.
pub async fn active_admins(
    config: &GatewayConfig,
    secrets: &GatewaySecrets,
    cancel: &CancellationToken,
) -> Result<Vec<String>, GatewayError> {
    let pool = Box::pin(crate::db::connect(config, secrets, cancel)).await?;
    let found = active_admins_in(&pool, config, cancel).await;
    pool.close().await;
    found
}

/// [`active_admins`] on an open pool (the gateway's tests use their own database).
///
/// # Errors
/// As [`active_admins`].
pub async fn active_admins_in(
    pool: &sqlx::PgPool,
    config: &GatewayConfig,
    cancel: &CancellationToken,
) -> Result<Vec<String>, GatewayError> {
    crate::io::bounded(config.io_timeout(), cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT email::text AS \"email!\" FROM users WHERE role = 'admin' AND disabled_at IS NULL ORDER BY email"
        )
        .fetch_all(pool)
        .await?)
    })
    .await
}

/// [`reset_link`] on an open pool (the gateway's tests use their own database).
///
/// # Errors
/// As [`reset_link`].
pub async fn reset_link_in(
    pool: &sqlx::PgPool,
    config: &GatewayConfig,
    email: &str,
    cancel: &CancellationToken,
) -> Result<ResetLink, GatewayError> {
    let (id, email, expires_at, secret) = crate::io::bounded(config.io_timeout(), cancel, async {
        let account = sqlx::query!(
            "SELECT id, email::text AS \"email!\" FROM users WHERE email = $1::text::citext",
            email
        )
        .fetch_optional(pool)
        .await?
        .ok_or(GatewayError::UserNotFound)?;
        let (secret, expires_at) =
            super::resets::make(pool, config.limits.reset_hours, account.id, None).await?;
        Ok((account.id, account.email, expires_at, secret))
    })
    .await?;
    tracing::info!(user_id = %id, "password reset link made from the host");
    Ok(ResetLink {
        email,
        link: super::resets::link(&config.public_origin, secret.expose_secret()).into(),
        expires_at,
    })
}
