//! An address without its version path (GW-U-359 to GW-U-361): some tools add `/v1` themselves, so their address, taken over as it
//! is, has no endpoint of any protocol here. When a check's first request finds none and the address has no path, the check looks
//! once whether the endpoint is at `<address>/v1`. It only says so; the route changes when a person saves it.
use super::{
    probe::{Failure, Probe, refuse_status},
    probe_hints::protocol_endpoint,
    request::{self, Operation},
};
use std::time::Duration;
use tqa_llm::Route;

/// How long the look may take, inside the check's own time.
const WAIT: Duration = Duration::from_secs(10);

/// `failure`, the first request's, with what the look under `/v1` found where there is reason to look.
pub(super) async fn look(route: &Route, probe: &Probe<'_>, mut failure: Failure) -> Failure {
    if failure.code == "endpoint_missing" && endpoint_there(route, probe, WAIT).await {
        failure.at_v1 = Some(true);
    }
    failure
}

/// Whether the route's protocol has an endpoint at the address with `/v1`, when the address has no path; within `wait`.
pub(super) async fn endpoint_there(route: &Route, probe: &Probe<'_>, wait: Duration) -> bool {
    let Some(there) = with_version(route) else {
        return false;
    };
    // An empty request: the endpoint refuses it at once, so no model is loaded or paid for.
    let Ok(asked) = request::build(
        probe.client,
        &there,
        Operation::of(route.protocol),
        probe.secret.as_ref(),
    ) else {
        return false;
    };
    let asked = asked
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("{}");
    let answered = async {
        match asked.send().await {
            Ok(response) => is_endpoint(response, probe).await,
            Err(_) => false,
        }
    };
    tokio::time::timeout(wait, answered).await.unwrap_or(false)
}

/// The route at its address with `/v1`; `None` when the address has a path already.
fn with_version(route: &Route) -> Option<Route> {
    let mut url = url::Url::parse(&route.base_url).ok()?;
    if !url.path().trim_matches('/').is_empty() {
        return None;
    }
    url.set_path("/v1");
    Some(Route {
        base_url: url.into(),
        ..route.clone()
    })
}

/// Whether this is a protocol endpoint's answer. A server's own failure is one: without `/v1` the same server has just said that there
/// is nothing. A page, a redirect and a missing path aren't.
async fn is_endpoint(response: reqwest::Response, probe: &Probe<'_>) -> bool {
    let status = response.status();
    if status.is_success() {
        return response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|kind| {
                let kind = kind.trim().to_ascii_lowercase();
                kind == "text/event-stream" || kind.ends_with("json")
            });
    }
    let refused = matches!(
        status.as_u16(),
        400 | 401 | 403 | 404 | 422 | 429 | 500..=599
    );
    refused
        && refuse_status(response, probe.secret.as_ref())
            .await
            .map_err(protocol_endpoint)
            .is_err_and(|failure| failure.code != "endpoint_missing")
}
