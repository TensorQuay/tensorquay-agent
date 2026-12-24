//! The API reasons for tqa-llm's route validator (ADR-0028): each typed reason maps 1:1, by its stable code, to a
//! closed API reason with the same code, so the file and the API refuse a route for the same reason (GW-U-031).
use crate::{GatewayError, InvalidReason};

/// The route fields each reason names. A reason tqa-llm adds later is `route_invalid` until it is named here and in
/// the API's closed list.
const FIELDS: [(InvalidReason, &str); 24] = [
    (InvalidReason::RouteNameInvalid, "name"),
    // The environments' reason too (GW-U-093): the name is a page's address.
    (InvalidReason::NameReserved, "name"),
    (InvalidReason::ModelEmpty, "model"),
    (InvalidReason::BaseUrlInvalid, "base_url"),
    (InvalidReason::KeyRefRequired, "key_ref"),
    (InvalidReason::KeyRefNotReference, "key_ref"),
    (InvalidReason::KeyRefReserved, "key_ref"),
    (InvalidReason::AuthHeaderInvalid, "auth"),
    (InvalidReason::AuthQueryInvalid, "auth"),
    (InvalidReason::ReasoningInvalid, "reasoning"),
    (InvalidReason::BudgetInvalid, "reasoning"),
    (InvalidReason::MaxOutputRequired, "max_output"),
    (InvalidReason::LimitOutOfRange, "limits"),
    (InvalidReason::ExtraBodyReserved, "extra_body"),
    (InvalidReason::ExtraHeaderInvalid, "extra_headers"),
    (InvalidReason::ExtraHeaderReserved, "extra_headers"),
    (InvalidReason::ExtraHeaderCredential, "extra_headers"),
    (InvalidReason::QuirkUnsupported, "quirks"),
    (InvalidReason::StrictInvalid, "strict"),
    (InvalidReason::SchemaKeywordsInvalid, "schema_keywords"),
    (InvalidReason::InstructionsRoleInvalid, "instructions_role"),
    (InvalidReason::FirstResponseInvalid, "first_response_secs"),
    (InvalidReason::HearingUnsupported, "hearing"),
    (InvalidReason::FallbackInvalid, "fallbacks"),
];

/// The API's refusal for the validator's error; a refusal without a route rule (a duplicate name) is `route_invalid`.
pub(crate) fn refusal(error: &tqa_llm::RegistryError) -> GatewayError {
    let (field, reason) = error
        .reason()
        .map_or(("route", InvalidReason::RouteInvalid), |reason| {
            reason_of(reason.code())
        });
    GatewayError::Invalid { field, reason }
}

/// The API's refusal for a route that no task could start on: the runtime's rule it breaks, as the route's field.
pub(crate) fn task_refusal(error: &tqa_types::FrameError) -> GatewayError {
    let (field, reason) = task_reason(error);
    GatewayError::Invalid { field, reason }
}

/// Whether a task can start on its own model, `name` (GW-I-600); one it falls back to is left out instead, where the
/// runtime's session is made (GW-I-601). A model that is gone is said elsewhere.
///
/// # Errors
/// `409 model_settings_invalid` with the model and its setting.
pub(crate) fn task_can_start(registry: &tqa_llm::Registry, name: &str) -> Result<(), GatewayError> {
    let Some(route) = registry.get(name) else {
        return Ok(());
    };
    crate::link::task_rules(route).map_err(|error| {
        let (field, reason) = task_reason(&error);
        GatewayError::ModelUnusable {
            route: route.name.clone(),
            field,
            reason,
        }
    })
}

fn task_reason(error: &tqa_types::FrameError) -> (&'static str, InvalidReason) {
    match error.path.trim_start_matches("route.") {
        "model" => ("model", InvalidReason::ValueTooLong),
        path if path.starts_with("reasoning") => ("reasoning", InvalidReason::ReasoningInvalid),
        "name" | "relay_path" => ("name", InvalidReason::RouteNameInvalid),
        _ => ("route", InvalidReason::RouteInvalid),
    }
}

/// The field and API reason for a validator reason's stable code.
pub(crate) fn reason_of(code: &str) -> (&'static str, InvalidReason) {
    FIELDS
        .iter()
        .find(|(reason, _)| reason.as_str() == code)
        .map_or(("route", InvalidReason::RouteInvalid), |(reason, field)| {
            (*field, *reason)
        })
}

#[cfg(test)]
#[path = "route_reasons_tests.rs"]
mod tests;
