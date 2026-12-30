//! Where the browser's pages in sight show private fields, for a saved screen's covers (TOOL-U-178, TOOL-U-179 and
//! TOOL-U-186): each page, and every frame in it, whichever process holds it.
use std::time::Duration;

use serde_json::{Value, json};

use super::{Browser, boxes, client::WORLD, fields};
use crate::builtin::computer::{
    driver::{DriverError, Passwords, Unsure},
    raster::Rect,
};

/// How long a page besides the one that opened last, or a frame, may take to say what it shows.
const PART_BOUND: Duration = Duration::from_secs(2);
/// The most frames of a page that are asked; a page with more isn't known.
const MAX_FRAMES: usize = 64;
/// How far a cover goes past its field, in screen pixels: each frame around it is drawn on whole pixels, so at a zoom a
/// column of the field stood beside its cover.
const MARGIN: u8 = 2;

/// Left, top, right and bottom.
type Area = [f64; 4];

/// A page, or a frame that another process holds, and how its own pixels lie in the page's.
struct Part {
    session: String,
    /// Where its left and top edges are in the page.
    origin: [f64; 2],
    /// The page's pixels to one of its own, across and down.
    scale: [f64; 2],
    /// What of it is in sight, in the page's pixels.
    sight: Area,
    /// It stands upright, so what is in it has a sure place.
    sure: bool,
}

impl Part {
    /// An area of its own, in the page's pixels.
    fn in_page(&self, [left, top, right, bottom]: Area) -> Area {
        let [x, y] = self.origin;
        let [across, down] = self.scale;
        [
            x + left * across,
            y + top * down,
            x + right * across,
            y + bottom * down,
        ]
    }
}

/// A rectangle with a margin around it.
fn wider(field: Rect, margin: u8) -> Rect {
    let (out, both) = (i32::from(margin), 2 * u32::from(margin));
    Rect::new(
        field.x.saturating_sub(out),
        field.y.saturating_sub(out),
        field.width.saturating_add(both),
        field.height.saturating_add(both),
    )
    .unwrap_or(field)
}

/// What two areas share, if anything.
fn shared(one: Area, two: Area) -> Option<Area> {
    let both = [
        one[0].max(two[0]),
        one[1].max(two[1]),
        one[2].min(two[2]),
        one[3].min(two[3]),
    ];
    (both[2] > both[0] && both[3] > both[1]).then_some(both)
}

/// The smallest area around a quad's points, and whether the quad is that area itself: upright, neither turned nor
/// mirrored.
fn around(quad: &Value) -> Option<(Area, bool)> {
    let points: Vec<f64> = quad.as_array()?.iter().filter_map(Value::as_f64).collect();
    let [x0, y0, x1, y1, x2, y2, x3, y3] = <[f64; 8]>::try_from(points).ok()?;
    let least = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
    let most = |values: [f64; 4]| values.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let (across, down) = ([x0, x1, x2, x3], [y0, y1, y2, y3]);
    let area = [least(across), least(down), most(across), most(down)];
    let upright = [
        area[0], area[1], area[2], area[1], area[2], area[3], area[0], area[3],
    ];
    let same = [x0, y0, x1, y1, x2, y2, x3, y3]
        .iter()
        .zip(upright)
        .all(|(point, corner)| (point - corner).abs() < 0.5);
    Some((area, same))
}

/// What a page says of its fields.
#[derive(Default)]
struct Shown {
    fields: Vec<Rect>,
    unsure: Option<Unsure>,
}

impl Shown {
    fn add(&mut self, field: Rect, sure: bool) {
        if !sure {
            self.unsure = Some(Unsure::NoPlace);
        }
        if !self.fields.contains(&field) {
            self.fields.push(field);
        }
    }
}

/// What a page or a frame answers, if it answers in time: one that a dialog has paused, or that hangs, never does.
async fn in_time<T>(read: impl Future<Output = Result<T, DriverError>>) -> Option<T> {
    let error = match tokio::time::timeout(PART_BOUND, read).await {
        Ok(Ok(read)) => return Some(read),
        Ok(Err(error)) => error,
        Err(_) => DriverError::Unavailable("no answer in time".into()),
    };
    tracing::warn!(%error, "computer: a page's or a frame's private fields aren't known");
    None
}

impl Browser {
    /// The private fields of every page in sight, or why where they are isn't sure.
    pub(super) async fn pages_passwords(&self) -> Result<Passwords, DriverError> {
        let mut others = self.open_pages().await?;
        let Some(target) = others.pop() else {
            // Its last page was closed: nothing of it is on the screen.
            return Ok(Passwords::default());
        };
        let (target, session) = self.attached(target).await?;
        let mut found = Passwords {
            window: target,
            ..Passwords::default()
        };
        // A page paused by a dialog can't be measured, and may show a password as text (TOOL-U-179). The dialog may
        // also open while the page is read.
        let read = match self.client.dialog() {
            Some(_) => None,
            None => Some(self.shown(&session).await),
        };
        let (Some(read), None) = (read, self.client.dialog()) else {
            found.unsure = Some(Unsure::Dialog);
            return Ok(found);
        };
        let mut pages = vec![read?];
        for other in &others {
            // It may be in sight all the same: beside developer tools, in another window, or as the tab the person went
            // back to. A page its own dialog has paused never answers.
            let asked = async { self.shown(&self.client.session(other).await?).await };
            pages.push(in_time(asked).await.unwrap_or(Shown {
                unsure: Some(Unsure::Unanswered),
                ..Shown::default()
            }));
        }
        for page in pages {
            found.unsure = page.unsure.or(found.unsure);
            found.fields.extend(page.fields);
        }
        Ok(found)
    }

    /// What a page shows, with all its frames.
    async fn shown(&self, session: &str) -> Result<Shown, DriverError> {
        let metrics = self.evaluate(session, boxes::METRICS).await?;
        let viewport = boxes::Viewport::from_metrics(&metrics)
            .ok_or_else(|| DriverError::Failed("the window's metrics are unreadable".into()))?;
        let mut shown = Shown::default();
        if !viewport.seen {
            return Ok(shown);
        }
        let sight = [
            0.0,
            0.0,
            viewport.width / viewport.scale,
            viewport.height / viewport.scale,
        ];
        let page = Part {
            session: session.to_owned(),
            origin: [0.0, 0.0],
            scale: [1.0, 1.0],
            sight,
            sure: viewport.sure,
        };
        let mut waiting = self.part(&page, &viewport, &mut shown).await?;
        for _ in 0..MAX_FRAMES {
            let Some((frame, holder)) = waiting.pop() else {
                return Ok(shown);
            };
            let read = async {
                match self.frame(&frame, holder).await? {
                    Some(frame) => self.part(&frame, &viewport, &mut shown).await,
                    None => Ok(Vec::new()),
                }
            };
            let Some(inner) = in_time(read).await else {
                shown.unsure = Some(Unsure::Unanswered);
                return Ok(shown);
            };
            waiting.extend(inner);
        }
        if !waiting.is_empty() {
            shown.unsure = Some(Unsure::Unanswered);
        }
        Ok(shown)
    }

    /// Adds what one part shows, and answers its frames in sight that another process holds, each with its place.
    async fn part(
        &self,
        part: &Part,
        viewport: &boxes::Viewport,
        shown: &mut Shown,
    ) -> Result<Vec<(String, Holder)>, DriverError> {
        let arguments = json!({"computedStyles": []});
        let snapshot = self
            .client
            .call(
                "DOMSnapshot.captureSnapshot",
                arguments,
                Some(&part.session),
            )
            .await?;
        let documents = fields::documents(&snapshot);
        let mut elsewhere = Vec::new();
        for document in &documents {
            let Some(sight) = self.sight(part, &documents, document).await? else {
                continue;
            };
            let mut quads = Vec::new();
            for field in &document.fields {
                quads.extend(self.quads(part, &json!({"backendNodeId": field})).await?);
            }
            quads.extend(self.once_passwords(part, &document.frame).await?);
            let fields = quads
                .iter()
                .filter_map(around)
                .filter_map(|(area, _)| shared(part.in_page(area), sight))
                .filter_map(|area| viewport.area(area).map(|field| wider(field, MARGIN)));
            for field in fields {
                shown.add(field, part.sure);
            }
            for holder in &document.elsewhere {
                elsewhere.extend(self.holder(part, *holder, sight).await?);
            }
        }
        Ok(elsewhere)
    }

    /// The frame an element holds for another process, and its place; none when it isn't in sight, or holds a picture or
    /// a plugin.
    async fn holder(
        &self,
        part: &Part,
        node: i64,
        sight: Area,
    ) -> Result<Option<(String, Holder)>, DriverError> {
        let Some((area, upright)) = self.content(part, node).await? else {
            return Ok(None);
        };
        let area = part.in_page(area);
        let Some(sight) = shared(area, sight) else {
            return Ok(None);
        };
        let node = json!({"backendNodeId": node});
        let node = self
            .client
            .call("DOM.describeNode", node, Some(&part.session))
            .await?;
        let place = Holder {
            area,
            sight,
            sure: part.sure && upright,
        };
        Ok(node["node"]["frameId"]
            .as_str()
            .map(|frame| (frame.to_owned(), place)))
    }

    /// A frame another process holds, laid into its place; none when it has no size.
    async fn frame(&self, frame: &str, holder: Holder) -> Result<Option<Part>, DriverError> {
        let session = self.client.session(frame).await?;
        let inner = self.evaluate(&session, "[innerWidth,innerHeight]").await?;
        let side = |index: usize| inner[index].as_f64().filter(|side| *side > 0.0);
        let (Some(width), Some(height)) = (side(0), side(1)) else {
            return Ok(None);
        };
        let [left, top, right, bottom] = holder.area;
        let scale = [(right - left) / width, (bottom - top) / height];
        Ok(Some(Part {
            session,
            origin: [left, top],
            scale,
            sight: holder.sight,
            sure: holder.sure,
        }))
    }

    /// What of a document is in sight, in the page's pixels: its frame's place, cut by each frame around it.
    async fn sight(
        &self,
        part: &Part,
        documents: &[fields::Document],
        document: &fields::Document,
    ) -> Result<Option<Area>, DriverError> {
        let mut sight = part.sight;
        let mut inner = document;
        for _ in documents {
            let Some((outer, holder)) = inner.holder else {
                break;
            };
            let Some((area, _)) = self.content(part, holder).await? else {
                return Ok(None);
            };
            let Some(cut) = shared(sight, part.in_page(area)) else {
                return Ok(None);
            };
            sight = cut;
            let Some(document) = documents.get(outer) else {
                break;
            };
            inner = document;
        }
        Ok(Some(sight))
    }

    /// Where an element's content stands, and whether it stands upright; none for one that shows nothing.
    async fn content(&self, part: &Part, node: i64) -> Result<Option<(Area, bool)>, DriverError> {
        // One that isn't shown has no quads, and its box would be an error.
        let node = json!({"backendNodeId": node});
        if self.quads(part, &node).await?.is_empty() {
            return Ok(None);
        }
        let model = self
            .client
            .call("DOM.getBoxModel", node, Some(&part.session))
            .await?;
        Ok(around(&model["model"]["content"]))
    }

    async fn quads(&self, part: &Part, node: &Value) -> Result<Vec<Value>, DriverError> {
        let answer = self
            .client
            .call("DOM.getContentQuads", node.clone(), Some(&part.session))
            .await?;
        Ok(answer["quads"].as_array().cloned().unwrap_or_default())
    }

    /// The fields of a frame's document that were password inputs and show their text now, by the memory the client
    /// keeps in a world of its own beside the page's ([`super::client::MEMORY`]).
    async fn once_passwords(&self, part: &Part, frame: &str) -> Result<Vec<Value>, DriverError> {
        let session = Some(part.session.as_str());
        let world = json!({"frameId": frame, "worldName": WORLD});
        let world = self
            .client
            .call("Page.createIsolatedWorld", world, session)
            .await?;
        let ask = |expression: String, value: bool| {
            let arguments = json!({"expression": expression, "contextId": world["executionContextId"],
                                   "returnByValue": value});
            self.client.call("Runtime.evaluate", arguments, session)
        };
        let count = ask("globalThis.tqaOnce ? tqaOnce().length : 0".into(), true).await?;
        let mut quads = Vec::new();
        for number in 0..count["result"]["value"].as_u64().unwrap_or(0) {
            let field = ask(format!("tqaOnce()[{number}]"), false).await?;
            if let Some(object) = field["result"]["objectId"].as_str() {
                quads.extend(self.quads(part, &json!({"objectId": object})).await?);
            }
        }
        Ok(quads)
    }
}

/// Where a frame that another process holds stands in the page.
struct Holder {
    area: Area,
    sight: Area,
    sure: bool,
}
