//! A stretch of a task's journal with neighbouring pieces of text put together (GW-I-662): a model's thinking and text are stored
//! as they came, so a run of 99 steps can have 42,000 events, nearly all of them a few letters.
use super::EventStore;
use crate::GatewayError;
use tqa_types::{Seq, ServerFrame};
use uuid::Uuid;

/// The most text that comes as one piece, and the largest piece that is put together with others. Written as JSON a letter
/// can take six bytes, and a page takes no frame over 256 KiB: 6 x (32 + 4) KiB are 216.
const JOINED: i64 = 32 * 1024;
const JOINABLE: i32 = 4 * 1024;
/// The most events one question looks at.
const LOOKED_AT: i64 = 50_000;

/// One event, or neighbouring pieces of a text as one: with the last one's sequence, so that a reader goes on behind it, and the
/// first one's time, which says when the text began.
pub(crate) struct Piece {
    pub frame: ServerFrame,
    /// How many events it stands for.
    pub joined: i64,
    /// What it takes as it is written.
    bytes: i64,
}

struct Row {
    seq: i64,
    joined: i64,
    frame: Option<serde_json::Value>,
    blob_key: Option<String>,
    text: Option<String>,
}

impl EventStore {
    /// The events after `after` through `through` with neighbouring pieces of a step's text or thinking put together, as many as
    /// fit into about `bytes`, one at least. `newest`, the journal's last event, always stands alone: its time tells a page
    /// the runtime's clock.
    ///
    /// # Errors
    /// Corrupt rows or unavailable storage.
    pub(crate) async fn pieces(
        &self,
        conversation: Uuid,
        (after, through): (i64, i64),
        newest: i64,
        bytes: i64,
    ) -> Result<Vec<Piece>, GatewayError> {
        crate::io::bounded(self.timeout, &self.cancel, async {
            // `island` is the same for events that follow each other without another between; `piece` divides a long one.
            let rows = sqlx::query_as!(
                Row,
                "WITH few AS (SELECT seq, run_id, step, frame, blob_key, \
                 CASE WHEN seq <> $4 AND frame->'event'->>'type' IN ('text.delta', 'reasoning.delta') \
                      AND octet_length(frame->'event'->>'text') <= $5 THEN frame->'event'->>'type' END AS kind \
                 FROM events WHERE conversation_id = $1 AND seq > $2 AND seq <= $3 ORDER BY seq LIMIT $6), \
                 placed AS (SELECT *, seq - row_number() OVER (PARTITION BY kind, run_id, step ORDER BY seq) AS island FROM few), \
                 divided AS (SELECT *, CASE WHEN kind IS NULL THEN seq ELSE sum(octet_length(frame->'event'->>'text')) \
                      OVER (PARTITION BY kind, run_id, step, island ORDER BY seq) / $7::bigint END AS piece FROM placed), \
                 pieces AS (SELECT max(seq) AS seq, count(*) AS joined, (array_agg(frame ORDER BY seq))[1] AS frame, \
                      (array_agg(blob_key ORDER BY seq))[1] AS blob_key, \
                      CASE WHEN count(*) > 1 THEN string_agg(frame->'event'->>'text', '' ORDER BY seq) END AS text \
                      FROM divided GROUP BY kind, run_id, step, island, piece), \
                 measured AS (SELECT *, row_number() OVER (ORDER BY seq) AS place, \
                      sum(COALESCE(pg_column_size(frame), 0) + COALESCE(octet_length(text), 0)) OVER (ORDER BY seq) AS size FROM pieces) \
                 SELECT seq AS \"seq!\", joined AS \"joined!\", frame, blob_key, text FROM measured \
                 WHERE place = 1 OR size <= $8 ORDER BY seq",
                conversation,
                after,
                through,
                newest,
                JOINABLE,
                LOOKED_AT,
                JOINED,
                bytes
            )
            .fetch_all(&self.pool)
            .await?;
            self.within(conversation, rows, bytes).await
        })
        .await
    }

    /// The rows' pieces, as many as go into `bytes`, and always the first. The table says what a frame takes there: a large
    /// one is pressed together, and one kept as a file takes nothing. So what goes out is counted here once more, and a turn
    /// full of files doesn't come as one answer.
    async fn within(
        &self,
        conversation: Uuid,
        rows: Vec<Row>,
        bytes: i64,
    ) -> Result<Vec<Piece>, GatewayError> {
        let mut pieces: Vec<Piece> = Vec::with_capacity(rows.len());
        let mut held = 0_i64;
        for row in rows {
            let piece = self.piece(conversation, row).await?;
            held = held.saturating_add(piece.bytes);
            if held > bytes && !pieces.is_empty() {
                break;
            }
            pieces.push(piece);
        }
        Ok(pieces)
    }

    async fn piece(&self, conversation: Uuid, row: Row) -> Result<Piece, GatewayError> {
        let bytes = match (row.frame, row.blob_key) {
            (Some(mut value), None) => {
                if let Some(text) = row.text {
                    value["seq"] = row.seq.into();
                    value["event"]["text"] = text.into();
                }
                serde_json::to_vec(&value).map_err(|_| GatewayError::StoreUnavailable)?
            }
            (None, Some(key)) => self.storage.read_blob(conversation, row.seq, &key).await?,
            _ => return Err(GatewayError::StoreUnavailable),
        };
        let frame = ServerFrame::parse(&bytes).map_err(|_| GatewayError::StoreUnavailable)?;
        if crate::wire::sequence(&frame) != Some(crate::wire::from_db_sequence(row.seq)?) {
            return Err(GatewayError::StoreUnavailable);
        }
        Ok(Piece {
            frame,
            joined: row.joined,
            bytes: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        })
    }
}

/// The sequence of a piece's last event.
pub(crate) fn last_of(piece: &Piece) -> Result<i64, GatewayError> {
    let seq: Seq = crate::wire::sequence(&piece.frame).ok_or(GatewayError::StoreUnavailable)?;
    crate::wire::db_sequence(seq)
}
