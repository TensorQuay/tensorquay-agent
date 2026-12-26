//! Explicit link-only projection using the shared protocol snapshot types.
use crate::{GatewayError, app::State};
use tqa_types::{
    ClientFrame, ConversationId, ReasoningSnapshot, RouteSnapshot, SandboxState, SandboxSummary,
    ServerFrame, WireProtocol, WorkspaceSnapshot,
};

/// A desktop task's step limit is at least this (ADR-0039 section 4 and answer 4); a profile may narrow it.
const DESKTOP_MAX_STEPS: u32 = 500;

/// The install's run limits for this environment: a desktop task takes many small steps, so its limit is at least
/// [`DESKTOP_MAX_STEPS`].
fn install_limits(
    mut install: tqa_types::RunLimits,
    environment: &tqa_types::Environment,
) -> tqa_types::RunLimits {
    if environment
        .capabilities
        .contains(&tqa_types::Capability::Desktop)
    {
        install.max_steps = install.max_steps.max(DESKTOP_MAX_STEPS);
    }
    install
}

/// The `computer` tool's caps for a desktop environment, from the administrator's settings (ADR-0039 section 4); none
/// for any other, whose runtime has no `computer` tool. The limits' bounds are the protocol's, so they always fit.
fn computer_limits(
    limits: &crate::settings::limits::Limits,
    environment: &tqa_types::Environment,
) -> Result<Option<tqa_types::ComputerLimits>, GatewayError> {
    if !environment
        .capabilities
        .contains(&tqa_types::Capability::Desktop)
    {
        return Ok(None);
    }
    tqa_types::ComputerLimits::new(
        limits.computer_max_screenshots_per_run,
        limits.computer_max_actions_per_run,
    )
    .map(Some)
    .map_err(|_| GatewayError::Configuration("computer limits out of their bounds"))
}

/// Publishes the registered sandbox's state before the runtime replays its write-ahead log.
pub(super) async fn ready(
    state: &State,
    conversation: &ConversationId,
) -> Result<(), GatewayError> {
    let resumed = state.events.watermark(conversation).await? != 0.into();
    let activity = state.events.run_activity(conversation).await?;
    notice(state, conversation, activity.registered_state(), resumed)
}

/// Publishes the client-facing sandbox state as an unsequenced control frame.
pub(super) fn notice(
    state: &State,
    conversation: &ConversationId,
    sandbox: SandboxState,
    resumed: bool,
) -> Result<(), GatewayError> {
    state.events.control(
        conversation,
        ServerFrame::SessionReady {
            conversation_id: conversation.clone(),
            resumed,
            sandbox: SandboxSummary::new(state.manager.sandbox_backend(conversation), sandbox),
            queue: None,
        },
    )
}

/// The task's sign-in switch (ADR-0039 section 6, amended for 18.0), said only when on and only to a runtime that can
/// read it; off is every runtime's starting point.
fn kept_sign_in(on: bool, revision: u16) -> Option<bool> {
    (on && revision >= tqa_types::KEEP_SIGN_IN_REVISION).then_some(true)
}

/// The install CA, only for a runtime that can take it (revision 11): an older one would refuse the whole configuration.
fn host_ca(state: &State, revision: u16) -> Option<String> {
    state
        .host_ca
        .as_ref()
        .filter(|_| revision >= tqa_types::HOST_KEYS_REVISION)
        .map(|ca| ca.bundle_pem())
}

/// What a session is made from: the task's row.
pub(crate) struct Record {
    model_route: String,
    template: String,
    mcp_servers: Vec<String>,
    connectors: Vec<String>,
    profile: Option<serde_json::Value>,
    keep_sign_in: bool,
    reasoning_level: Option<String>,
}

/// The task's row, for a session or to compare with what one was told.
///
/// # Errors
/// `404` for a task that isn't active; a store failure.
pub(crate) async fn record(pool: &sqlx::PgPool, id: uuid::Uuid) -> Result<Record, GatewayError> {
    let row = sqlx::query!(
        "SELECT model_route,template,mcp_servers,connectors,profile,keep_sign_in,reasoning_level FROM conversations WHERE id=$1 AND state='active'",
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(GatewayError::NotFound)?;
    Ok(Record {
        model_route: row.model_route,
        template: row.template,
        mcp_servers: row.mcp_servers,
        connectors: row.connectors,
        profile: row.profile,
        keep_sign_in: row.keep_sign_in,
        reasoning_level: row.reasoning_level,
    })
}

/// What a task's runs may use, as its session is told it. The link keeps this, and a turn goes only while it is what the
/// task has now (GW-I-482, GW-I-483).
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Given {
    /// The tool servers and connectors: a runtime takes another list with a new registration.
    pub servers: Vec<tqa_types::McpServer>,
    /// Its profile's tools, instructions and skills: a runtime never takes others, so they need a new sandbox.
    pub profile: Option<tqa_types::ProfileSnapshot>,
}

/// What a session of the task would be given now.
///
/// # Errors
/// A profile copy this gateway can't read or send.
pub(crate) fn given(
    config: &crate::GatewayConfig,
    settings: &crate::settings::Snapshot,
    record: &Record,
) -> Result<Given, GatewayError> {
    let (_, profile) = crate::profiles::effective(config.run_limits, record.profile.clone())?;
    Ok(Given {
        servers: super::mcp::entries(
            &config.mcp,
            &settings.connectors,
            &record.template,
            (&record.mcp_servers, &record.connectors),
        ),
        profile,
    })
}

/// The `session.config` for a runtime at or above the protocol floor, and what it gives the task's runs.
pub(super) async fn encode(
    state: &State,
    conversation: &ConversationId,
    revision: u16,
) -> Result<(String, Given), GatewayError> {
    let id = crate::conversations::uuid(conversation)?;
    let record = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        record(&state.pool, id),
    )
    .await?;
    // One snapshot for the primary route, its fallbacks and the connectors (ADR-0028).
    let settings = state.settings.current();
    let given = given(&state.config, &settings, &record)?;
    let name = record.model_route;
    // The profile's engine, from the conversation's own copy (never a ProfileSnapshot field): the link has already
    // refused a runtime older than revision 9 for it.
    let engine = record
        .profile
        .as_ref()
        .and_then(|profile| profile.get("decision_engine"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let environment = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        crate::environments::binding(&state.pool, id),
    )
    .await?
    .environment()?;
    // The install's limits apply at every session; a profile copy only narrows them (ADR-0012).
    let install = install_limits(state.config.run_limits, &environment);
    let (limits, _) = crate::profiles::effective(install, record.profile)?;
    let decision_engine = engine
        .map(|engine| decision_engine(&settings.decision_engines, &engine))
        .transpose()?;
    let level = record.reasoning_level.as_deref();
    let (route, fallback_routes) = snapshots_at(state, &settings.registry, &name, level, revision)?;
    let last_stored_seq = state.events.watermark(conversation).await?;
    // A workspace created from git is cloned by the runtime into the empty workspace.
    let workspace = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        crate::workspaces::of_conversation(&state.pool, id),
    )
    .await?;
    let frame = ClientFrame::SessionConfig {
        gateway_revision: Some(tqa_types::PROTOCOL_REVISION),
        run_host_keys: run_host_keys(state, conversation, revision).await,
        // The administrator's caps for a desktop environment; a change applies at the next session.
        computer_limits: computer_limits(&settings.limits, &environment)?,
        keep_sign_in: kept_sign_in(record.keep_sign_in, revision),
        // Whether watchers may wake the task (ADR-0042): only to a runtime that reads revision 17, which starts none
        // without it (review of #270, F4, F10).
        watchers: (revision >= tqa_types::WATCHERS_REVISION)
            .then_some(state.config.tasks.watcher_wakes_per_hour > 0),
        host_ca: host_ca(state, revision),
        conversation_id: conversation.clone(),
        last_stored_seq,
        route,
        // The sites the sandbox may reach, for the prompt (ADR-0035); a change applies at the next session.
        network: crate::egress::network_snapshot(&settings, state.config.egress.disabled),
        limits,
        environment,
        workspace: WorkspaceSnapshot {
            display: "/workspace".into(),
            clone: workspace
                .source_url
                .map(|url| tqa_types::WorkspaceClone { url, r#ref: None }),
        },
        protocol: 1,
        fallback_routes,
        mcp: given.servers.clone(),
        profile: given.profile.clone(),
        decision_engine,
    };
    let encoded = serde_json::to_string(&frame)?;
    ClientFrame::parse(encoded.as_bytes())
        .map_err(|_| GatewayError::Configuration("invalid runtime session snapshot"))?;
    Ok((encoded, given))
}

/// The runtime's view of the engine a profile names: its relay path, deadline and exposure, never its address or
/// credential. A missing or disabled engine refuses the session, never runs it without the engine (ADR-0013 point 6).
///
/// # Errors
/// `409 decision_engine_unavailable` when the engine is gone or disabled.
/// Whether the engine `name` is stored and enabled.
pub(super) fn engine_available(
    engines: &[crate::decision_engines::EngineDocument],
    name: &str,
) -> bool {
    engines
        .iter()
        .any(|engine| engine.name == name && engine.enabled)
}

fn decision_engine(
    engines: &[crate::decision_engines::EngineDocument],
    name: &str,
) -> Result<tqa_types::DecisionEngineSnapshot, GatewayError> {
    let engine = engines
        .iter()
        .find(|engine| engine.name == name && engine.enabled)
        .ok_or(GatewayError::Conflict("decision_engine_unavailable"))?;
    Ok(tqa_types::DecisionEngineSnapshot {
        name: engine.name.clone(),
        relay_path: tqa_types::DecisionEngineSnapshot::relay_path_for(&engine.name),
        timeout_ms: engine.timeout_ms,
        exposure: engine.exposure,
        points: engine.protocol.points(),
    })
}

/// The route's admin-declared fallbacks (074), in order, each as the runtime sees any route: its relay path and
/// the same request limit. The registry has already refused unknown names, cycles and more than three. One whose settings
/// the runtime would refuse is left out, said in the log: it must not stop a task whose own model works (GW-I-601).
///
/// # Errors
/// Fails when a fallback is no longer registered or uses an unsupported protocol.
pub(crate) fn fallback_snapshots(
    state: &State,
    registry: &tqa_llm::Registry,
    name: &str,
) -> Result<Vec<RouteSnapshot>, GatewayError> {
    let route = registry.get(name).ok_or(GatewayError::StoreUnavailable)?;
    route
        .fallbacks
        .iter()
        .filter(|fallback| {
            let broken = registry
                .get(fallback)
                .and_then(|route| task_rules(route).err());
            if let Some(error) = &broken {
                tracing::warn!(route = %name, %fallback, field = %error.path, rule = %error.detail,
                    "a task runs without this fallback model until its settings are changed");
            }
            broken.is_none()
        })
        .map(|fallback| route_snapshot(state, registry, fallback))
        .collect()
}

/// The task's route and its fallbacks as the runtime sees them, each with the task's reasoning level in place of its
/// default where it allows that level (ADR-0047). `revision` is the runtime's: one below 18 can't read `hearing`, so it
/// isn't told, and its model hears nothing until its environment is built again. A model that was deleted gets a stand-in,
/// so the task keeps its sandbox and its watchers until someone chooses another one (GW-I-612).
///
/// # Errors
/// As [`route_snapshot`] and [`fallback_snapshots`].
pub(crate) fn snapshots_at(
    state: &State,
    registry: &tqa_llm::Registry,
    name: &str,
    level: Option<&str>,
    revision: u16,
) -> Result<(RouteSnapshot, Vec<RouteSnapshot>), GatewayError> {
    if registry.get(name).is_none() {
        return Ok((stand_in(state, name)?, Vec::new()));
    }
    let as_read = |route| for_revision(with_level(route, level), revision);
    let route = as_read(route_snapshot(state, registry, name)?);
    let fallbacks = fallback_snapshots(state, registry, name)?
        .into_iter()
        .map(as_read)
        .collect();
    Ok((route, fallbacks))
}

/// What a task whose model was deleted runs on: the name and its relay path, where the relay answers that the model is
/// gone. The runtime needs a model only once a run asks it something, and that run then ends with the cause.
///
/// # Errors
/// A request limit outside the protocol's range, or a name no runtime takes.
fn stand_in(state: &State, name: &str) -> Result<RouteSnapshot, GatewayError> {
    let max_request_bytes = u32::try_from(state.config.relay.body_bytes)
        .map_err(|_| GatewayError::Configuration("relay body limit exceeds the protocol range"))?;
    let snapshot = gone(name, max_request_bytes)?;
    snapshot
        .validate()
        .map_err(|_| GatewayError::Configuration("invalid runtime route snapshot"))?;
    Ok(snapshot)
}

/// The window of a deleted model's stand-in, beyond any history. With none the runtime guesses a small one, and a long
/// history would be folded, or refused as too long, before the relay could say why. Not the largest number there is:
/// every runtime already out computes with it, so one hundred times this still fits its 32 bits.
const GONE_WINDOW: u32 = 16_777_216;

/// [`stand_in`]'s snapshot, not yet checked by the runtime's rules.
pub(super) fn gone(name: &str, max_request_bytes: u32) -> Result<RouteSnapshot, GatewayError> {
    Ok(RouteSnapshot {
        name: name.to_owned(),
        protocol: WireProtocol::OpenAiChat,
        model: name.to_owned(),
        relay_path: relay_path(name)?,
        context_window: Some(GONE_WINDOW),
        max_output: None,
        native_tools: true,
        parallel_tools: false,
        vision: false,
        reasoning: None,
        max_request_bytes: Some(max_request_bytes),
        cache_hint: tqa_types::CacheHint::default(),
        first_response_secs: None,
        pixel_grounding: false,
        hearing: false,
    })
}

/// The snapshot without what a runtime announcing `revision` would refuse as unknown.
pub(crate) fn for_revision(mut route: RouteSnapshot, revision: u16) -> RouteSnapshot {
    route.hearing &= revision >= tqa_types::HEARING_REVISION;
    route
}

/// The snapshot with `level` as its reasoning default when the route allows it (ADR-0047); a level it doesn't allow,
/// none, or a route that takes no level leaves the route's own default. The runtime sends the default with every
/// request, so a runtime of any release applies the task's level.
pub(crate) fn with_level(mut route: RouteSnapshot, level: Option<&str>) -> RouteSnapshot {
    if let (Some(reasoning), Some(level)) = (route.reasoning.as_mut(), level)
        && reasoning.allowed.iter().any(|allowed| allowed == level)
    {
        level.clone_into(&mut reasoning.default);
    }
    route
}

/// The runtime's view of a registered route: its relay path and limits, never credentials or upstream settings.
///
/// # Errors
/// Fails when the stored route is no longer registered or uses an unsupported protocol.
pub(crate) fn route_snapshot(
    state: &State,
    registry: &tqa_llm::Registry,
    name: &str,
) -> Result<RouteSnapshot, GatewayError> {
    let route = registry.get(name).ok_or(GatewayError::StoreUnavailable)?;
    // The relay refuses a larger body; the runtime keeps its requests (images included) within it (071).
    let max_request_bytes = u32::try_from(state.config.relay.body_bytes)
        .map_err(|_| GatewayError::Configuration("relay body limit exceeds the protocol range"))?;
    let snapshot = snapshot(route, max_request_bytes)?;
    snapshot.validate().map_err(|error| {
        tracing::error!(route = %route.name, field = %error.path, rule = %error.detail,
            "this model's settings are refused by a task's runtime; no task can start on it");
        GatewayError::Configuration("invalid runtime route snapshot")
    })?;
    Ok(snapshot)
}

/// What a task's start asks of `route`, asked before one starts: at Save, by Check route, and when the stored routes are
/// read (GW-I-599). It is the runtime's own check of the snapshot it would be sent, so the two can't differ.
///
/// # Errors
/// The runtime's rule the route breaks, with its field. A protocol no runtime speaks is the registry's to refuse.
pub(crate) fn task_rules(route: &tqa_llm::Route) -> Result<(), tqa_types::FrameError> {
    snapshot(route, tqa_types::DEFAULT_MAX_REQUEST_BYTES)
        .map_or(Ok(()), |snapshot| snapshot.validate())
}

/// The relay's path for a route, its name as one segment.
fn relay_path(name: &str) -> Result<String, GatewayError> {
    let mut relay = url::Url::parse("http://gateway/").map_err(|_| GatewayError::Io)?;
    relay
        .path_segments_mut()
        .map_err(|()| GatewayError::Io)?
        .clear()
        .extend(["relay", "r", name]);
    Ok(relay.path().to_owned())
}

/// The route's first-response bound in whole seconds: its setting, else 300 for a local route and 60 otherwise.
pub(crate) fn first_response_secs(route: &tqa_llm::Route) -> u32 {
    u32::try_from(
        route
            .first_response(crate::relay::local_route(route))
            .as_secs(),
    )
    .unwrap_or(u32::MAX)
}

/// The runtime's view of `route`, not yet checked by the runtime's rules.
fn snapshot(route: &tqa_llm::Route, max_request_bytes: u32) -> Result<RouteSnapshot, GatewayError> {
    let protocol = match route.protocol {
        tqa_llm::Protocol::OpenAiChat => WireProtocol::OpenAiChat,
        tqa_llm::Protocol::OpenAiResponses => WireProtocol::OpenAiResponses,
        tqa_llm::Protocol::AnthropicMessages => WireProtocol::AnthropicMessages,
        _ => {
            return Err(GatewayError::Configuration(
                "unsupported session wire protocol",
            ));
        }
    };
    Ok(RouteSnapshot {
        name: route.name.clone(),
        protocol,
        model: route.model.clone(),
        relay_path: relay_path(&route.name)?,
        context_window: route.limits.context_window,
        max_output: route.limits.max_output,
        native_tools: route.native_tools,
        parallel_tools: route.parallel_tools,
        vision: route.vision,
        reasoning: route.reasoning.as_ref().map(|reasoning| ReasoningSnapshot {
            allowed: reasoning.allowed.clone(),
            default: reasoning.default.clone(),
            budget_tokens: reasoning.budget_tokens.clone(),
        }),
        max_request_bytes: Some(max_request_bytes),
        cache_hint: route.cache_hint,
        // The relay waits this long for the model's first byte (its own setting, else by where the model runs); the
        // runtime's wait follows it.
        first_response_secs: Some(first_response_secs(route)),
        // The administrator's route setting arrives with the gateway's half of ADR-0039; off until then.
        pixel_grounding: false,
        hearing: route.hearing,
    })
}

/// The keys of a run in progress, newly minted for the runtime registering now, which gives them to the run when it
/// resumes (GW-I-165); none for a runtime below revision 11. Keys are a convenience, never a condition: when they can't
/// be minted the configuration goes without them.
async fn run_host_keys(
    state: &State,
    conversation: &ConversationId,
    revision: u16,
) -> Vec<tqa_types::HostKeyGrant> {
    let (Ok(id), Some((sandbox, _))) = (
        crate::conversations::uuid(conversation),
        state.links.sandbox(conversation),
    ) else {
        return Vec::new();
    };
    if revision < tqa_types::HOST_KEYS_REVISION {
        return Vec::new();
    }
    let settings = state.settings.current();
    let minted = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        crate::host_keys::for_resume(
            &state.pool,
            (id, sandbox.as_str()),
            (&settings.egress, state.config.egress.disabled),
        ),
    )
    .await;
    minted.unwrap_or_else(|error| {
        tracing::warn!(conversation_id = %conversation, code = error.code(), "a resumed run goes without its host keys");
        Vec::new()
    })
}
