//! Session snapshots cloned into each run; refreshed routes apply to future runs.
use crate::RuntimeError;
use tqa_types::{
    ClientFrame, ConversationId, DecisionEngineSnapshot, Environment, McpServer, NetworkSnapshot,
    ProfileSnapshot, RouteSnapshot, RunLimits, Seq, WorkspaceSnapshot,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Session {
    pub conversation: ConversationId,
    pub route: RouteSnapshot,
    /// The task's network allow-list for the prompt (ADR-0035 §3); a changed list applies from the next registration.
    pub network: NetworkSnapshot,
    pub limits: RunLimits,
    pub workspace: WorkspaceSnapshot,
    pub environment: Environment,
    pub protocol: u16,
    /// Admin-declared fallback routes, adopted with the route on `session.update`.
    pub fallback_routes: Vec<RouteSnapshot>,
    /// MCP servers; a changed list applies at the next run (ADR-0011).
    pub mcp: Vec<McpServer>,
    /// The agent profile the runs apply: instructions, a built-in tool allow-list and a skills filter (ADR-0012).
    pub profile: Option<ProfileSnapshot>,
    /// The decision engine the runs consult over the relay; none means the model decides (ADR-0013, revision 9).
    pub decision_engine: Option<DecisionEngineSnapshot>,
    /// The gateway's announced protocol revision; absent from gateways older than revision 9. Not frozen: a gateway
    /// upgraded between registrations announces its new revision.
    pub gateway_revision: Option<u16>,
    /// The install CA the sandbox trusts for keyed hosts, PEM (revision 11, ADR-0037 §6); none from a gateway without
    /// one. Not frozen: a rotation reaches the next registration.
    pub host_ca: Option<String>,
    /// The keys of a run in progress, minted for this sandbox, which that run gets when it resumes (revision 11,
    /// ADR-0037 §3). Not frozen: every registration brings its own.
    pub run_host_keys: Vec<tqa_types::HostKeyGrant>,
    /// The `computer` tool's per-run caps (revision 14, ADR-0039 section 4); the defaults when the gateway sent none.
    /// Not frozen: an administrator's change reaches the next registration.
    pub computer_limits: tqa_types::ComputerLimits,
    /// Whether the task keeps the desktop browser's sign-in across runs (revision 15, ADR-0039 section 6, amended for
    /// 18.0); false from a gateway that says nothing. Not frozen: `screen.keep_sign_in` changes it mid-session.
    pub keep_sign_in: bool,
    /// Whether the task's watchers may wake it (revision 17, ADR-0042); false from a gateway that says nothing, which
    /// couldn't read their events. Not frozen: a later registration says it again.
    pub watchers: bool,
}
impl Session {
    pub fn parse(frame: ClientFrame) -> Result<(Self, Seq), RuntimeError> {
        let ClientFrame::SessionConfig {
            conversation_id,
            last_stored_seq,
            route,
            network,
            limits,
            workspace,
            environment,
            protocol,
            fallback_routes,
            mcp,
            profile,
            decision_engine,
            gateway_revision,
            host_ca,
            run_host_keys,
            computer_limits,
            keep_sign_in,
            watchers,
            ..
        } = frame
        else {
            return Err(RuntimeError::Frame);
        };
        Ok((
            Self {
                conversation: conversation_id,
                route,
                network,
                limits,
                workspace,
                environment,
                protocol,
                fallback_routes,
                mcp,
                profile,
                decision_engine,
                gateway_revision,
                host_ca,
                run_host_keys,
                computer_limits: computer_limits.unwrap_or_default(),
                keep_sign_in: keep_sign_in.unwrap_or(false),
                watchers: watchers.unwrap_or(false),
            },
            last_stored_seq,
        ))
    }
    /// Whether the gateway gives a task's history by the page's size and from its last summary on.
    pub(crate) fn sized_history(&self) -> bool {
        self.gateway_revision >= Some(tqa_types::HISTORY_FROM_SUMMARY_REVISION)
    }
    /// A later registration of the same session, after a redial: every field that isn't frozen is taken, so the next
    /// run has it (RT-I-086). `compare_frozen` has refused a changed frozen field first. Named one by one, never with
    /// `..`: a new field doesn't compile here until someone decides whether it is frozen. Returns whether the sign-in
    /// switch went from on to off, which the runtime acts on as on `screen.keep_sign_in` (RT-I-085).
    pub(crate) fn registered_again(&mut self, next: Self) -> bool {
        let Self {
            // Frozen: `compare_frozen` refused a change.
            conversation: _,
            limits: _,
            workspace: _,
            environment: _,
            protocol: _,
            profile: _,
            decision_engine: _,
            // A resumed run's keys, used at the session's first registration only: a run going on keeps its own.
            run_host_keys: _,
            // Not frozen: the next run has them; the watchers' switch and the sign-in switch act at once.
            route,
            network,
            fallback_routes,
            mcp,
            gateway_revision,
            host_ca,
            computer_limits,
            keep_sign_in,
            watchers,
        } = next;
        let released = self.keep_sign_in && !keep_sign_in;
        self.route = route;
        self.network = network;
        self.fallback_routes = fallback_routes;
        self.mcp = mcp;
        self.gateway_revision = gateway_revision;
        self.host_ca = host_ca;
        self.computer_limits = computer_limits;
        self.keep_sign_in = keep_sign_in;
        self.watchers = watchers;
        released
    }
    pub fn compare_frozen(&self, next: &Self) -> Result<(), RuntimeError> {
        for (changed, field) in [
            (self.conversation != next.conversation, "conversation_id"),
            (self.protocol != next.protocol, "protocol"),
            (self.limits != next.limits, "limits"),
            (self.workspace != next.workspace, "workspace"),
            (self.environment != next.environment, "environment"),
            (self.profile != next.profile, "profile"),
            (
                self.decision_engine != next.decision_engine,
                "decision_engine",
            ),
        ] {
            if changed {
                return Err(RuntimeError::SnapshotChanged(field));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
