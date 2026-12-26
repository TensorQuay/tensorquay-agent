use super::{ClientAddress, Line, Role, User, looking::Credential, token};
use crate::{GatewayError, app::State};
use axum::{
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, request::Parts},
};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use secrecy::ExposeSecret;
use std::sync::Arc;
use uuid::Uuid;

/// The caller, by session cookie or by personal API token. A request with an `Authorization` header is
/// authenticated only by that token: a cookie on the same request is ignored, and a bad token is `401`.
pub(crate) struct Authz(pub User);

/// The caller by session cookie only: token and user administration.
pub(crate) struct SessionAuthz(pub User);

/// The caller as [`Authz`] finds them, of a request that stays open: with its place in the register of open lines, which
/// it keeps for as long as anything goes over it (GW-I-460).
pub(crate) struct Viewing {
    pub user: User,
    pub line: Line,
}

/// The caller and what they signed in with. A request with an `Authorization` header is judged by its token alone.
async fn known(parts: &Parts, state: &State) -> Result<(User, Credential), GatewayError> {
    let (user, credential) = if parts.headers.contains_key(AUTHORIZATION) {
        let (user, token) = by_token(parts, state).await?;
        (user, Credential::Token(token))
    } else {
        let (user, sign_in) = by_cookie(parts, state).await?;
        (user, Credential::SignIn(sign_in))
    };
    active(state, user.id).await?;
    Ok((user, credential))
}

/// Personal API tokens carry this prefix; runtime tokens never do, so neither can stand in for the other.
pub(crate) const TOKEN_PREFIX: &str = "tqa_pat_";

impl FromRequestParts<Arc<State>> for Authz {
    type Rejection = GatewayError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<State>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(known(parts, state).await?.0))
    }
}

impl FromRequestParts<Arc<State>> for Viewing {
    type Rejection = GatewayError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<State>,
    ) -> Result<Self, Self::Rejection> {
        let (user, credential) = known(parts, state).await?;
        let line = state.looking.open(credential, user.role);
        Ok(Self { user, line })
    }
}

impl FromRequestParts<Arc<State>> for SessionAuthz {
    type Rejection = GatewayError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<State>,
    ) -> Result<Self, Self::Rejection> {
        if parts.headers.contains_key(AUTHORIZATION) {
            return Err(GatewayError::SessionRequired);
        }
        let (user, _) = by_cookie(parts, state).await?;
        active(state, user.id).await?;
        Ok(Self(user))
    }
}

/// Records that the account was active, at most once a minute: a no-op update otherwise.
async fn active(state: &State, user: uuid::Uuid) -> Result<(), GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!("UPDATE users SET last_active_at=CURRENT_TIMESTAMP WHERE id=$1 AND (last_active_at IS NULL OR last_active_at<CURRENT_TIMESTAMP-INTERVAL '1 minute')", user)
            .execute(&state.pool).await?;
        Ok(())
    }).await
}

/// The person whose cookie the request carries, and their stored sign-in, which alone says how long it lasts.
async fn by_cookie(parts: &Parts, state: &State) -> Result<(User, Uuid), GatewayError> {
    let jar = CookieJar::from_headers(&parts.headers);
    let value = jar.get("tqa_session").ok_or(GatewayError::Unauthorized)?;
    let hash = token::credential(value.value())?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let record = sqlx::query!(
            "SELECT s.id AS sign_in, u.id, u.email::text AS \"email!\", u.role FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.token_hash=$1 AND s.expires_at>CURRENT_TIMESTAMP AND u.disabled_at IS NULL", hash)
            .fetch_optional(&state.pool).await?.ok_or(GatewayError::Unauthorized)?;
        Ok((User { id: record.id, email: record.email, role: Role::parse(&record.role)? }, record.sign_in))
    }).await
}

/// Authenticates a personal API token: its person, and the token's id. Failures are counted per address; a limited
/// address is refused first.
async fn by_token(parts: &Parts, state: &State) -> Result<(User, Uuid), GatewayError> {
    let ClientAddress(address) = ClientAddress::of(parts, state)?;
    let now = tokio::time::Instant::now();
    state.token_failures.check(address, now)?;
    let known = match token::bearer(&parts.headers) {
        Ok(secret) if secret.expose_secret().starts_with(TOKEN_PREFIX) => {
            lookup(state, &token::digest(secret.expose_secret())).await?
        }
        _ => None,
    };
    if let Some(known) = known {
        return Ok(known);
    }
    state.token_failures.fail(address, now)?;
    Err(GatewayError::Unauthorized)
}

async fn lookup(state: &State, hash: &[u8]) -> Result<Option<(User, Uuid)>, GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let Some(record) = sqlx::query!(
            "SELECT t.id AS token_id, u.id, u.email::text AS \"email!\", u.role FROM api_tokens t JOIN users u ON u.id=t.user_id WHERE t.token_hash=$1 AND t.revoked_at IS NULL AND t.expires_at>CURRENT_TIMESTAMP AND u.disabled_at IS NULL", hash)
            .fetch_optional(&state.pool).await? else { return Ok(None) };
        // At most one write a minute per token, not one per request.
        sqlx::query!("UPDATE api_tokens SET last_used_at=CURRENT_TIMESTAMP WHERE id=$1 AND (last_used_at IS NULL OR last_used_at<CURRENT_TIMESTAMP-INTERVAL '1 minute')", record.token_id)
            .execute(&state.pool).await?;
        Ok(Some((User { id: record.id, email: record.email, role: Role::parse(&record.role)? }, record.token_id)))
    }).await
}

pub(super) async fn create(state: &State, user: &User) -> Result<Cookie<'static>, GatewayError> {
    let plaintext = token::mint()?;
    let hash = token::digest(plaintext.expose_secret());
    let id = uuid::Uuid::now_v7();
    let seconds = i64::try_from(state.config.session_ttl.as_secs())
        .map_err(|_| GatewayError::Configuration("session TTL is too large"))?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!("INSERT INTO sessions (id, user_id, token_hash, expires_at) VALUES ($1, $2, $3, CURRENT_TIMESTAMP + $4::bigint * INTERVAL '1 second')", id, user.id, hash, seconds)
            .execute(&state.pool).await?;
        Ok(())
    }).await?;
    // The browser drops a cookie by a clock of its own, and a sign-in may be extended (ADR-0039 section 6): so the cookie
    // outlasts every `session_ttl`, and the stored sign-in alone says when it ends.
    let kept = i64::from(crate::config::LONGEST_SESSION_SECONDS);
    Ok(cookie(state, plaintext.expose_secret().to_owned(), kept))
}

pub(super) async fn revoke(
    state: &State,
    jar: &CookieJar,
) -> Result<Cookie<'static>, GatewayError> {
    if let Some(session) = jar.get("tqa_session") {
        let hash = token::credential(session.value())?;
        crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
            sqlx::query!("DELETE FROM sessions WHERE token_hash=$1", hash)
                .execute(&state.pool)
                .await?;
            Ok(())
        })
        .await?;
        // What this browser has open ends with it.
        state.looking.look_now();
    }
    Ok(cookie(state, String::new(), 0))
}

fn cookie(state: &State, value: String, seconds: i64) -> Cookie<'static> {
    Cookie::build(("tqa_session", value))
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.config.public_origin.scheme() == "https")
        .path("/")
        .max_age(time::Duration::seconds(seconds))
        .build()
}
