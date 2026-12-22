//! The time zone a person's browser sends with their messages (GW-I-570).
use crate::{GatewayError, app::State};

/// Keeps `zone` as the person's, when it isn't already, by the name the sandboxes know it by. The caller has checked
/// its shape.
pub(crate) async fn keep(
    state: &State,
    person: uuid::Uuid,
    zone: &str,
) -> Result<(), GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "UPDATE users SET time_zone = $2, updated_at = CURRENT_TIMESTAMP WHERE id = $1 AND time_zone IS DISTINCT FROM $2",
            person,
            tqa_types::current_time_zone(zone)
        )
        .execute(&state.pool)
        .await?;
        Ok(())
    })
    .await
}
