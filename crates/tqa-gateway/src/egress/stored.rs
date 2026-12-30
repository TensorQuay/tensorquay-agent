//! A task's refused sites (ADR-0035 §3's amendment), kept beside its history for a page opened after the live
//! `egress_denied` frame: by run, host, port and reason, newest first, paged as the uses lists are. The host is the one the
//! program asked for in the allow-list's canonical form, never an address it resolved to. Read by who may read the task's
//! events.
use super::notice::Refused;
use crate::{GatewayError, app::State, auth::Authz};
use axum::{
    Json,
    extract::{Path, RawQuery},
};
use serde::Serialize;
use std::sync::Arc;
use time::OffsetDateTime;
use tqa_types::ConversationId;
use uuid::Uuid;

/// How many different refusals of one run are shown, and of no run. One more is stored, which says that there were more.
const SHOWN_OF_A_RUN: i64 = 50;

/// The task's open run; `None` when none is (a process left behind).
///
/// # Errors
/// Storage failure or the IO bound.
pub(super) async fn open_run(
    state: &State,
    conversation: &ConversationId,
) -> Result<Option<String>, GatewayError> {
    let conversation = crate::conversations::uuid(conversation)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT CASE WHEN e.lifecycle IN ('run.started', 'run.resumed') THEN e.run_id END FROM events e \
             WHERE e.conversation_id=$1 AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1",
            conversation
        )
        .fetch_optional(&state.pool)
        .await?
        .flatten())
    })
    .await
}

/// Keeps one refusal: a new row, or the time of the one that is there. Past a run's bound nothing new is kept.
///
/// # Errors
/// Storage failure or the IO bound.
pub(super) async fn keep(state: &State, refused: &Refused) -> Result<(), GatewayError> {
    let conversation = crate::conversations::uuid(&refused.conversation)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "INSERT INTO egress_refusals (id, conversation_id, run_id, host, port, reason) \
             SELECT $1, $2, $3, $4, $5, $6 WHERE (SELECT count(*) FROM egress_refusals r WHERE r.conversation_id=$2 \
             AND r.run_id IS NOT DISTINCT FROM $3 AND (r.host, r.port, r.reason) <> ($4, $5, $6)) <= $7 \
             ON CONFLICT (conversation_id, run_id, host, port, reason) DO UPDATE SET last_at=CURRENT_TIMESTAMP",
            Uuid::now_v7(),
            conversation,
            refused.run,
            refused.host,
            i32::from(refused.port),
            refused.reason,
            SHOWN_OF_A_RUN
        )
        .execute(&state.pool)
        .await?;
        Ok(())
    })
    .await
}

/// A page of a task's refused sites; `next` is the `before` of the following page, if there is one.
#[derive(Debug, Serialize)]
pub(crate) struct Page {
    items: Vec<Item>,
    next: Option<Uuid>,
    /// Whether some run of the task was refused more sites than are kept.
    more: bool,
}

/// One refused site of one run, for one reason.
#[derive(Debug, Serialize)]
struct Item {
    id: Uuid,
    run_id: Option<String>,
    host: String,
    port: i32,
    reason: String,
    #[serde(with = "time::serde::rfc3339")]
    first_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    last_at: OffsetDateTime,
}

/// `GET /api/v1/conversations/{id}/egress-refusals?limit=1..=100&before=<id>`: the task's refused sites, newest first.
///
/// Newest by the time a site was first refused, which never changes: a site tried again while the pages are read keeps
/// its place, so no row comes twice and none is passed over (GW-I-751). Its `last_at` says when it was last tried.
///
/// # Errors
/// As the events answer: `403` for a task the caller may not read the events of, `404` for one that doesn't exist;
/// `400 invalid_request` for the paging; a store failure.
pub(crate) async fn list(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    RawQuery(query): RawQuery,
) -> Result<Json<Page>, GatewayError> {
    crate::conversations::authorize(&state, &user, &id, false).await?;
    let paging = crate::secrets::reads::paging(query.as_deref())?;
    let conversation = crate::conversations::uuid(&id)?;
    let (mut items, more) = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        // A run's first ones are the ones shown, so a row never leaves the list for a later one.
        let items = sqlx::query_as!(
            Item,
            "SELECT id, run_id, host, port, reason, first_at, last_at FROM (SELECT *, row_number() OVER \
             (PARTITION BY run_id ORDER BY first_at, id) AS place FROM egress_refusals WHERE conversation_id=$1) r \
             WHERE place <= $2 AND ($3::uuid IS NULL OR (first_at, id) < (SELECT first_at, id FROM egress_refusals \
             WHERE id=$3 AND conversation_id=$1)) ORDER BY first_at DESC, id DESC LIMIT $4",
            conversation,
            SHOWN_OF_A_RUN,
            paging.before,
            paging.limit + 1
        )
        .fetch_all(&state.pool)
        .await?;
        let more = sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM egress_refusals WHERE conversation_id=$1 GROUP BY run_id HAVING count(*) > $2) \
             AS \"more!\"",
            conversation,
            SHOWN_OF_A_RUN
        )
        .fetch_one(&state.pool)
        .await?;
        Ok((items, more))
    })
    .await?;
    let limit = usize::try_from(paging.limit).unwrap_or(usize::MAX);
    let next = items
        .get(limit)
        .and_then(|_| items.get(limit.saturating_sub(1)))
        .map(|row| row.id);
    items.truncate(limit);
    Ok(Json(Page { items, next, more }))
}
