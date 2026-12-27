//! The gateway's connections to the web part. An idle one is kept for a moment, and a page that is lost because the web
//! part closed it just then is asked for once more.

use super::CONNECT_TIMEOUT;
use std::{cell::Cell, error::Error, io::ErrorKind, time::Duration};
use tower::util::MapRequestLayer;

/// Clearly shorter than the web part keeps an idle connection: Node says five seconds and closes it after six.
const IDLE: Duration = Duration::from_secs(4);

tokio::task_local! {
    /// Whether a connection was opened for the request this task sends.
    static OPENED: Cell<bool>;
}

pub(super) struct Link {
    kept: reqwest::Client,
    /// Keeps no connection: other idle ones may have ended in the same moment.
    new: reqwest::Client,
}

impl Link {
    pub(super) fn new() -> reqwest::Result<Self> {
        Ok(Self {
            kept: client()
                .pool_idle_timeout(IDLE)
                .connector_layer(MapRequestLayer::new(opened))
                .build()?,
            new: client().pool_max_idle_per_host(0).build()?,
        })
    }

    /// Sends a page's request, which has no body. One that was written on a kept connection and got no answer because the
    /// connection ended is sent once more, on a new one.
    pub(super) async fn send(
        &self,
        request: reqwest::Request,
    ) -> reqwest::Result<reqwest::Response> {
        let again = request.try_clone();
        let send = async {
            let answer = self.kept.execute(request).await;
            (answer, OPENED.with(Cell::get))
        };
        match (OPENED.scope(Cell::new(false), send).await, again) {
            ((Err(error), false), Some(again)) if ended(&error) => {
                tracing::debug!(
                    "the web part ended a kept connection: its page is asked for once more"
                );
                self.new.execute(again).await
            }
            ((answer, _), _) => answer,
        }
    }
}

fn client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
}

/// Notes a connection the client opens, in the task of the request it is for.
fn opened<T>(target: T) -> T {
    let _ = OPENED.try_with(|opened| opened.set(true));
    target
}

/// Whether the connection ended before an answer: closed or reset, not an answer that makes no sense.
fn ended(error: &reqwest::Error) -> bool {
    std::iter::successors(error.source(), |error| (*error).source()).any(|error| {
        error
            .downcast_ref::<hyper::Error>()
            .is_some_and(|error| error.is_incomplete_message() || error.is_canceled())
            || error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::BrokenPipe
                )
            })
    })
}
