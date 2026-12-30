use super::EventStore;
use crate::GatewayError;
use tqa_types::{ConversationId, LeftOutPart, Seq, ServerFrame};
use uuid::Uuid;

struct Record {
    seq: i64,
    frame: Option<serde_json::Value>,
    blob_key: Option<String>,
}

impl EventStore {
    pub(crate) async fn watermark(
        &self,
        conversation: &ConversationId,
    ) -> Result<Seq, GatewayError> {
        let id = crate::conversations::uuid(conversation)?;
        crate::io::bounded(self.timeout, &self.cancel, async {
            let last =
                sqlx::query_scalar!("SELECT MAX(seq) FROM events WHERE conversation_id=$1", id)
                    .fetch_one(&self.pool)
                    .await?
                    .unwrap_or(0);
            crate::wire::from_db_sequence(last)
        })
        .await
    }

    pub(crate) async fn read_through(
        &self,
        conversation: &ConversationId,
        after: Seq,
        watermark: i64,
        limit: u32,
    ) -> Result<Vec<ServerFrame>, GatewayError> {
        if !(1..=self.page_cap).contains(&limit) {
            return Err(GatewayError::BadRequest(
                "event page limit is out of bounds",
            ));
        }
        let id = crate::conversations::uuid(conversation)?;
        let after = crate::wire::db_sequence(after)?;
        crate::io::bounded(self.timeout, &self.cancel, async {
            let rows = sqlx::query_as!(Record, "SELECT seq,frame,blob_key FROM events WHERE conversation_id=$1 AND seq>$2 AND seq<=$3 ORDER BY seq LIMIT $4", id, after, watermark, i64::from(limit)).fetch_all(&self.pool).await?;
            let mut result = Vec::with_capacity(rows.len());
            for record in rows { result.push(self.decode(id, record).await?); }
            Ok(result)
        }).await
    }

    /// A page after `after` of at most `limit` events and about `bytes` of them, one event at least. The database leaves out what
    /// is too much by its stored size, so a page of large events never stands in memory whole; as JSON they are larger, and
    /// that is counted here.
    ///
    /// # Errors
    /// As [`EventStore::read`].
    pub(crate) async fn read_sized(
        &self,
        conversation: &ConversationId,
        after: Seq,
        (limit, bytes): (u32, u32),
    ) -> Result<Vec<ServerFrame>, GatewayError> {
        if !(1..=self.page_cap).contains(&limit) {
            return Err(GatewayError::BadRequest(
                "event page limit is out of bounds",
            ));
        }
        let id = crate::conversations::uuid(conversation)?;
        let after = crate::wire::db_sequence(after)?;
        crate::io::bounded(self.timeout, &self.cancel, async {
            let rows = sqlx::query_as!(
                Record,
                "SELECT seq AS \"seq!\", frame, blob_key FROM (SELECT seq, frame, blob_key, \
                 sum(COALESCE(pg_column_size(frame), 0)) OVER (ORDER BY seq) AS size, row_number() OVER (ORDER BY seq) AS place \
                 FROM (SELECT seq, frame, blob_key FROM events WHERE conversation_id = $1 AND seq > $2 ORDER BY seq LIMIT $3) few) page \
                 WHERE place = 1 OR size <= $4 ORDER BY seq",
                id,
                after,
                i64::from(limit),
                i64::from(bytes)
            )
            .fetch_all(&self.pool)
            .await?;
            self.up_to(id, rows, bytes as usize).await
        })
        .await
    }

    /// The rows' events until they are more than `bytes` as JSON; the first always.
    async fn up_to(
        &self,
        id: Uuid,
        rows: Vec<Record>,
        bytes: usize,
    ) -> Result<Vec<ServerFrame>, GatewayError> {
        let mut result = Vec::with_capacity(rows.len());
        let mut taken = 0_usize;
        for record in rows {
            let (frame, size) = self.decode_sized(id, record).await?;
            taken = taken.saturating_add(size);
            if !result.is_empty() && taken > bytes {
                break;
            }
            result.push(frame);
        }
        Ok(result)
    }

    /// Every choice of what is left out in the task's journal, in order (ADR-0048).
    ///
    /// # Errors
    /// Corrupt rows or unavailable storage.
    pub(crate) async fn choices(
        &self,
        conversation: Uuid,
    ) -> Result<Vec<(Seq, Vec<LeftOutPart>)>, GatewayError> {
        crate::io::bounded(self.timeout, &self.cancel, async {
            let rows = sqlx::query!(
                "SELECT seq, parts FROM left_out_choices WHERE conversation_id = $1 ORDER BY seq",
                conversation
            )
            .fetch_all(&self.pool)
            .await?;
            rows.into_iter()
                .map(|row| {
                    let parts = serde_json::from_value(row.parts);
                    let parts = parts.map_err(|_| GatewayError::StoreUnavailable)?;
                    Ok((crate::wire::from_db_sequence(row.seq)?, parts))
                })
                .collect()
        })
        .await
    }

    /// Whether `run` is a run of this conversation: its `run.started` or `run.resumed` is stored (the lifecycle index).
    ///
    /// # Errors
    /// A store failure.
    pub(crate) async fn has_run(
        &self,
        conversation: Uuid,
        run: &str,
    ) -> Result<bool, GatewayError> {
        crate::io::bounded(self.timeout, &self.cancel, async {
            Ok(sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=$1 AND lifecycle IN ('run.started','run.resumed') AND run_id=$2) AS \"found!\"",
                conversation,
                run
            )
            .fetch_one(&self.pool)
            .await?)
        })
        .await
    }

    /// A page after `after` read in the caller's transaction, under its locks; blob-backed rows resolved.
    ///
    /// # Errors
    /// Corrupt rows or unavailable storage.
    pub(super) async fn page_in(
        &self,
        transaction: &mut sqlx::PgConnection,
        id: Uuid,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ServerFrame>, GatewayError> {
        let watermark = i64::MAX;
        let rows = sqlx::query_as!(Record, "SELECT seq,frame,blob_key FROM events WHERE conversation_id=$1 AND seq>$2 AND seq<=$3 ORDER BY seq LIMIT $4", id, after, watermark, i64::from(limit)).fetch_all(transaction).await?;
        let mut result = Vec::with_capacity(rows.len());
        for record in rows {
            result.push(self.decode(id, record).await?);
        }
        Ok(result)
    }

    async fn decode(
        &self,
        conversation: Uuid,
        record: Record,
    ) -> Result<ServerFrame, GatewayError> {
        self.decode_sized(conversation, record)
            .await
            .map(|(frame, _)| frame)
    }

    /// The row's frame, and its size as JSON.
    async fn decode_sized(
        &self,
        conversation: Uuid,
        record: Record,
    ) -> Result<(ServerFrame, usize), GatewayError> {
        let bytes = match (record.frame, record.blob_key) {
            (Some(value), None) => {
                serde_json::to_vec(&value).map_err(|_| GatewayError::StoreUnavailable)?
            }
            (None, Some(key)) => {
                self.storage
                    .read_blob(conversation, record.seq, &key)
                    .await?
            }
            _ => return Err(GatewayError::StoreUnavailable),
        };
        let frame = ServerFrame::parse(&bytes).map_err(|_| GatewayError::StoreUnavailable)?;
        if crate::wire::sequence(&frame) != Some(crate::wire::from_db_sequence(record.seq)?) {
            return Err(GatewayError::StoreUnavailable);
        }
        Ok((frame, bytes.len()))
    }
}
