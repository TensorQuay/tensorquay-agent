//! The last turns of a task, whole, for a page that shows its newest part first (GW-I-661).
//!
//! A turn begins right behind the end of the run before it, so no run is ever cut in two, and what stands between two runs belongs to the
//! later one. A part that its person left out (ADR-0048) counts as one turn and isn't sent: a page shows it as one line, with
//! how many messages it holds.
use super::{left_out, service};
use crate::{
    GatewayError,
    app::State,
    auth::Authz,
    events::{Piece, last_of, messages},
    wire::db_sequence,
};
use axum::{
    Json,
    extract::{Path, Query, State as AppState},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::{collections::VecDeque, sync::Arc};
use tqa_types::{ConversationId, ServerFrame};
use uuid::Uuid;

const TURNS: u32 = 30;
const MOST_TURNS: u32 = 100;
const BYTES: u32 = 1024 * 1024;
const MOST_BYTES: u32 = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Asked {
    /// The turns before this event; the last ones without it.
    before: Option<u64>,
    limit: Option<u32>,
    bytes: Option<u32>,
    /// Goes on in a turn that was too much for one answer, after this event...
    after: Option<u64>,
    /// ...and through this one.
    through: Option<u64>,
}

#[derive(Serialize)]
pub(crate) struct Turns {
    /// Where the answer begins, a left-out part at its top counted in: the next question's `before`.
    from: i64,
    /// In order; between two of them lies a left-out part, and nothing else.
    segments: Vec<Segment>,
    /// The turn isn't whole yet: what to ask for next.
    goes_on: Option<GoesOn>,
    /// The messages before the first segment that aren't left out; 0 where the task begins.
    earlier: usize,
    left_out: Vec<Part>,
}

#[derive(Serialize)]
struct Segment {
    from: i64,
    /// Its last event here: in a turn that goes on, not the turn's own.
    through: i64,
    /// The run that ended last before it: what comes late belongs to that one.
    run: Option<Ended>,
    items: Vec<serde_json::Value>,
}

#[derive(Serialize)]
struct Ended {
    id: String,
    status: &'static str,
}

#[derive(Serialize)]
struct GoesOn {
    after: i64,
    through: i64,
}

#[derive(Serialize)]
struct Part {
    from: i64,
    through: i64,
    messages: usize,
}

/// A turn's place in the journal, or a left-out part's.
#[derive(Clone, Copy)]
struct Place {
    from: i64,
    through: i64,
    left_out: bool,
}

/// `GET /conversations/{id}/turns`: the last turns of a task, or those before an event.
///
/// # Errors
/// `400` for a question out of its bounds; `403` for anyone but the task's owner, `404` for a task that is gone.
pub(crate) async fn get(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    Query(asked): Query<Asked>,
) -> Result<Json<Turns>, GatewayError> {
    service::authorize(&state, &user, &id, false).await?;
    let conversation = super::uuid(&id)?;
    let last = db_sequence(state.events.watermark(&id).await?)?;
    let bytes = bounded(asked.bytes, BYTES, MOST_BYTES)?;
    let journal = Journal {
        state: &state,
        conversation,
        last,
    };
    if asked.after.is_some() || asked.through.is_some() {
        return journal.goes_on(&asked, bytes).await.map(Json);
    }
    let limit = usize::try_from(bounded(asked.limit, TURNS, MOST_TURNS)?).unwrap_or(1);
    let end = match asked.before {
        Some(before) => (db_sequence(before.into())? - 1).min(last),
        None => last,
    };
    journal.turns(end, limit, bytes).await.map(Json)
}

fn bounded(asked: Option<u32>, usual: u32, most: u32) -> Result<i64, GatewayError> {
    let value = asked.unwrap_or(usual);
    if (1..=most).contains(&value) {
        Ok(value.into())
    } else {
        Err(GatewayError::BadRequest("a number is out of its bounds"))
    }
}

struct Journal<'a> {
    state: &'a State,
    conversation: Uuid,
    /// Its last event as the question came.
    last: i64,
}

impl Journal<'_> {
    /// More of a turn that was too much for one answer.
    async fn goes_on(&self, asked: &Asked, bytes: i64) -> Result<Turns, GatewayError> {
        let (Some(after), Some(through), None, None) =
            (asked.after, asked.through, asked.before, asked.limit)
        else {
            return Err(GatewayError::BadRequest(
                "after and through go together, and with nothing but bytes",
            ));
        };
        let (after, through) = (db_sequence(after.into())?, db_sequence(through.into())?);
        if after >= through || through > self.last {
            return Err(GatewayError::BadRequest("there is no such stretch"));
        }
        let pieces = self.read((after, through), bytes).await?;
        let read = reached(&pieces, after)?;
        Ok(Turns {
            from: after + 1,
            segments: vec![Segment {
                from: after + 1,
                through: read,
                run: None,
                items: shown(pieces)?,
            }],
            goes_on: (read < through).then_some(GoesOn {
                after: read,
                through,
            }),
            earlier: 0,
            left_out: Vec::new(),
        })
    }

    /// The last turns through `end`: as many whole ones as fit, one at least.
    async fn turns(&self, end: i64, limit: usize, bytes: i64) -> Result<Turns, GatewayError> {
        let parts = self.parts().await?;
        let places = self.places(end, limit, &parts).await?;
        let mut segments: VecDeque<Segment> = VecDeque::new();
        let (mut goes_on, mut room, mut from) = (None, bytes, end + 1);
        // From the newest on; `apart`: a left-out part lies before the segment that was begun last.
        let mut apart = true;
        for place in places {
            if place.left_out {
                (apart, from) = (true, place.from);
                continue;
            }
            let first = segments.is_empty();
            let pieces = self
                .read((place.from - 1, place.through), room.max(1))
                .await?;
            let read = reached(&pieces, place.from - 1)?;
            if read < place.through && !first {
                break;
            }
            if read < place.through {
                goes_on = Some(GoesOn {
                    after: read,
                    through: place.through,
                });
            }
            let items = shown(pieces)?;
            room -= size(&items);
            from = place.from;
            put(&mut segments, (place.from, read), items, apart);
            apart = false;
            if goes_on.is_some() || room <= 0 {
                break;
            }
        }
        for segment in &mut segments {
            segment.run = self.ended_before(segment.from).await?;
        }
        let (earlier, left_out) = self.counted(from, &parts).await?;
        Ok(Turns {
            from,
            segments: segments.into(),
            goes_on,
            earlier,
            left_out,
        })
    }

    async fn read(&self, stretch: (i64, i64), bytes: i64) -> Result<Vec<Piece>, GatewayError> {
        let events = &self.state.events;
        events
            .pieces(self.conversation, stretch, self.last, bytes)
            .await
    }

    /// The left-out parts, as places, in order.
    async fn parts(&self) -> Result<Vec<Place>, GatewayError> {
        let parts = self
            .bounded(async |connection| left_out::chosen(connection, self.conversation).await)
            .await?;
        parts
            .unwrap_or_default()
            .iter()
            .map(|part| {
                Ok(Place {
                    from: db_sequence(part.from)?,
                    through: db_sequence(part.through)?,
                    left_out: true,
                })
            })
            .collect()
    }

    /// Where the last `limit` turns and left-out parts through `end` stand, the newest first.
    async fn places(
        &self,
        end: i64,
        limit: usize,
        parts: &[Place],
    ) -> Result<Vec<Place>, GatewayError> {
        let mut places: Vec<Place> = Vec::new();
        let mut through = end;
        while through > 0 && places.len() < limit {
            if let Some(part) = parts.iter().find(|part| holds(part, through)) {
                places.push(*part);
                through = part.from - 1;
                continue;
            }
            // Between two parts, or before the first: the ends of runs there, the newest first.
            let floor = parts.iter().map(|part| part.through);
            let floor = floor.filter(|end| *end < through).max().unwrap_or(0);
            let wanted = limit - places.len();
            let ends = self.run_ends((floor, through), wanted).await?;
            let whole = ends.len() < wanted;
            for end in ends {
                places.push(turn(end + 1, through));
                through = end;
            }
            if whole && through > floor {
                places.push(turn(floor + 1, through));
                through = floor;
            }
        }
        places.truncate(limit);
        Ok(places)
    }

    /// The runs' ends between two events, neither of them counted, the newest first.
    async fn run_ends(
        &self,
        (after, before): (i64, i64),
        limit: usize,
    ) -> Result<Vec<i64>, GatewayError> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.bounded(async |connection| {
            Ok(sqlx::query_scalar!(
                "SELECT seq FROM events WHERE conversation_id = $1 AND seq > $2 AND seq < $3 AND lifecycle IS NOT NULL \
                 AND lifecycle IN ('run.completed', 'run.failed', 'run.cancelled') ORDER BY seq DESC LIMIT $4",
                self.conversation,
                after,
                before,
                limit
            )
            .fetch_all(connection)
            .await?)
        })
        .await
    }

    async fn ended_before(&self, from: i64) -> Result<Option<Ended>, GatewayError> {
        let row = self
            .bounded(async |connection| {
                Ok(sqlx::query!(
                    "SELECT COALESCE(run_id, frame->'event'->>'run_id') AS \"run!\", lifecycle AS \"lifecycle!\" FROM events \
                     WHERE conversation_id = $1 AND seq < $2 AND lifecycle IS NOT NULL \
                     AND lifecycle IN ('run.completed', 'run.failed', 'run.cancelled') ORDER BY seq DESC LIMIT 1",
                    self.conversation,
                    from
                )
                .fetch_optional(connection)
                .await?)
            })
            .await?;
        Ok(row.map(|row| Ended {
            id: row.run,
            status: match row.lifecycle.as_str() {
                "run.completed" => "completed",
                "run.failed" => "failed",
                _ => "cancelled",
            },
        }))
    }

    /// How many messages stand before `from` and aren't left out, and how many each left-out part holds.
    async fn counted(
        &self,
        from: i64,
        parts: &[Place],
    ) -> Result<(usize, Vec<Part>), GatewayError> {
        let through = parts.iter().map(|part| part.through + 1).max().unwrap_or(0);
        let end = Some(from.max(through));
        let all = self
            .bounded(async |connection| {
                messages(connection, &self.state.storage, self.conversation, (0, end)).await
            })
            .await?;
        let inside = |part: &Place| {
            all.iter()
                .filter(|message| holds(part, message.seq))
                .count()
        };
        let held = parts.iter().map(|part| Part {
            from: part.from,
            through: part.through,
            messages: inside(part),
        });
        let earlier = all.iter().filter(|message| {
            message.seq < from && !parts.iter().any(|part| holds(part, message.seq))
        });
        Ok((earlier.count(), held.collect()))
    }

    async fn bounded<T>(
        &self,
        ask: impl AsyncFnOnce(&mut PgConnection) -> Result<T, GatewayError>,
    ) -> Result<T, GatewayError> {
        let state = self.state;
        crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
            let mut connection = state.pool.acquire().await?;
            ask(&mut connection).await
        })
        .await
    }
}

const fn turn(from: i64, through: i64) -> Place {
    Place {
        from,
        through,
        left_out: false,
    }
}

const fn holds(place: &Place, seq: i64) -> bool {
    place.from <= seq && seq <= place.through
}

/// The last event the pieces hold.
fn reached(pieces: &[Piece], after: i64) -> Result<i64, GatewayError> {
    pieces.last().map_or(Ok(after), last_of)
}

/// Puts a turn before the segments there are: into the first of them, or as one of its own behind a left-out part.
fn put(
    segments: &mut VecDeque<Segment>,
    (from, through): (i64, i64),
    mut items: Vec<serde_json::Value>,
    apart: bool,
) {
    match segments.front_mut() {
        Some(segment) if !apart => {
            items.append(&mut segment.items);
            segment.items = items;
            segment.from = from;
        }
        _ => segments.push_front(Segment {
            from,
            through,
            run: None,
            items,
        }),
    }
}

/// The events as a client gets them, each with how many it stands for when it is more than one.
fn shown(pieces: Vec<Piece>) -> Result<Vec<serde_json::Value>, GatewayError> {
    let one = |piece: Piece| {
        let frame = ServerFrame::for_clients(piece.frame);
        let mut item = serde_json::to_value(frame).map_err(|_| GatewayError::StoreUnavailable)?;
        if piece.joined > 1 {
            item["joined"] = piece.joined.into();
        }
        Ok(item)
    };
    pieces.into_iter().map(one).collect()
}

fn size(items: &[serde_json::Value]) -> i64 {
    let bytes: usize = items.iter().map(|item| item.to_string().len()).sum();
    i64::try_from(bytes).unwrap_or(i64::MAX)
}
