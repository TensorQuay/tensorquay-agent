import { type Failure, gatewayCode, provideTable } from "./failure-registry";

/**
 * Which run failures have their own plain words, and the words: data only, with no catalogue loaded, so a browser spec
 * can check the page against it (failure-copy.ts words them in the reader's language). It loads with the failure copy
 * (failure-keys.ts), off the task page's first scripts (WEB-U-014).
 */

/** A start that failed for something about the environment, for the server it runs on, or for time. */
const ENVIRONMENT: Failure = {
  reason: "fail.environment",
  next: "fail.environmentNext",
  admin: "fail.environmentAdminNext",
};
const SERVER: Failure = {
  reason: "fail.server",
  next: "fail.serverNext",
  admin: "fail.serverAdminNext",
  adminReason: "fail.serverAdmin",
};
const SLOW: Failure = {
  reason: "fail.slowStart",
  next: "fail.slowStartNext",
  admin: "fail.slowStartAdminNext",
};

/**
 * Every failure code a run can stop with, in plain words. The runtime's recorded reason is a diagnostic, never shown;
 * failure-copy.test.tsx fails when the protocol gains a code without words here.
 */
const FAILURE_COPY: Readonly<Record<string, Failure>> = {
  provider_error: { reason: "run.providerError", next: "fail.providerNext" },
  budget: { reason: "run.budget", next: "fail.continueNext" },
  reply_cut: { reason: "run.replyCut", next: "fail.replyCutNext" },
  repeated_failure: { reason: "fail.repeated", next: "fail.repeatedNext" },
  no_progress: { reason: "fail.noProgress", next: "fail.noProgressNext" },
  fallback_parse: {
    reason: "run.fallbackParse",
    next: "fail.againOrModelNext",
  },
  io: { reason: "fail.io", next: "fail.againNext" },
  internal: { reason: "fail.internal", next: "fail.internalNext" },
  sandbox_failed: { reason: "fail.sandbox", next: "fail.sandboxNext" },
  // The same story as its "Not sent" notice (failure.agent).
  runtime_start_failed: {
    reason: "fail.runtimeStart",
    next: "fail.runtimeStartNext",
  },
  // A failed start whose cause is known (startFailure): a full memory or history stays full when it is sent again
  // (WEB-U-817).
  start_memory: { reason: "fail.memory", next: "fail.memoryNext" },
  // Killed from outside, and the engine doesn't say why (GW-I-690): most likely the memory. It is a guess, and a message
  // brings the task back (WEB-U-870).
  start_killed: { reason: "fail.killed", next: "fail.killedNext" },
  start_history: { reason: "fail.historyFull", next: "fail.historyFullNext" },
  // Older than this version needs; for what was left out it is `runtime_too_old` (startFailure).
  start_too_old: ENVIRONMENT,
  // The other causes, by who can help (WEB-U-822).
  start_image: ENVIRONMENT,
  start_setting: ENVIRONMENT,
  start_environment: ENVIRONMENT,
  start_engine: SERVER,
  start_host: SERVER,
  start_network: SERVER,
  start_agent_settings: SERVER,
  start_slow: SLOW,
  start_no_answer: SLOW,
  action_failed: { reason: "fail.action", next: "fail.againNext" },
  workspace_quota: {
    reason: "fail.workspaceQuota",
    next: "fail.workspaceQuotaNext",
  },
  state_quota: { reason: "fail.stateQuota", next: "fail.stateQuotaNext" },
  decision_stop: { reason: "fail.decisionStop", next: "fail.continueNext" },
  decision_engine_unavailable: {
    reason: "fail.decisionUnavailable",
    next: "fail.decisionRestoreNext",
  },
  decision_engine_budget_spent: {
    reason: "fail.decisionBudget",
    next: "fail.adminRaiseNext",
  },
  approvals_removed: {
    reason: "fail.approvalsRemoved",
    next: "fail.continueNext",
  },
  egress_denied: { reason: "fail.egress", next: "fail.egressNext" },
  host_keys_unsupported: {
    reason: "fail.hostKeysUnsupported",
    next: "fail.hostKeysUnsupportedNext",
  },
  left_out_unreadable: {
    reason: "fail.leftOutUnreadable",
    next: "fail.leftOutUnreadableNext",
  },
  busy: { reason: "fail.busy", next: "fail.againNext" },
  restarting: { reason: "fail.restarting", next: "fail.againNext" },
  store_unavailable: { reason: "fail.store", next: "fail.againNext" },
  permission_binding: { reason: "fail.protocol", next: "fail.protocolNext" },
  unknown_frame: { reason: "fail.protocol", next: "fail.protocolNext" },
  invalid_frame: { reason: "fail.protocol", next: "fail.protocolNext" },
  seq_gap: { reason: "fail.protocol", next: "fail.protocolNext" },
  unsupported_protocol: { reason: "fail.protocol", next: "fail.protocolNext" },
};

/**
 * A reply cut while the model was still thinking: its whole output limit went on reasoning, with no answer and no
 * call. The runtime's reason starts with these words (CORE-U-072), as a budget stop's names its limit (WEB-U-109).
 */
const THINKING_CUT = "the model spent its whole output limit thinking";
const THINKING: Failure = {
  reason: "run.thinkingCut",
  next: "fail.thinkingCutNext",
};
/** The same cut when an unset window narrowed the answer's room below Max output: the window is what to set (CORE-U-097). */
const THINKING_WINDOW = "; window not set";
const THINKING_NARROWED: Failure = {
  reason: "run.thinkingCut",
  next: "fail.thinkingCutUnsetNext",
};

/**
 * A model that answered with nothing, every try (the runtime's `empty_response`, CORE-U): nothing refused the request,
 * so it isn't worded as a refusal (WEB-U-364, the 16e first hour). The runtime's reason starts with the code.
 */
/**
 * A lead's or helper's run ended by its agent team's spent budget (the gateway's `team_budget`, which the runtime ends
 * as `budget` with the reason "gateway.team_budget 409"): the team's budget, as its end note says (WEB-U-374).
 */
const TEAM_BUDGET: Failure = {
  reason: "run.teamBudget",
  next: "fail.teamBudgetNext",
};

/**
 * A helper stopped at its team's helpers' share of the budget (the gateway's `team_budget_helpers`, GW-I-304): its own
 * page says what happened to it and who writes up, never the lead's "carry on without them" (WEB-U-394, real-world use
 * before 17.0).
 */
const TEAM_BUDGET_HELPER: Failure = {
  reason: "fail.teamBudgetHelper",
  next: "fail.teamBudgetHelperNext",
};

/**
 * A member task's woken run stopped at its channel's spent budget (the gateway's `channel_budget`, which the runtime
 * ends as `budget`, CORE-U-093): the channel's budget, and who can raise it (WEB-U-516, ADR-0014's amendment of 20 Nov
 * 2026).
 */
const CHANNEL_BUDGET: Failure = {
  reason: "run.channelBudget",
  next: "fail.channelBudgetNext",
};

/**
 * Refused inside the answer (the runtime's `protocol`, LLM-U-059): each new message sends the same conversation, so it
 * is refused again; another model may take it, waiting doesn't help (WEB-U-722).
 */
const REFUSED: Failure = {
  reason: "run.providerError",
  next: "fail.gwForbiddenNext",
};

const EMPTY_REPLY: Failure = {
  reason: "run.emptyReply",
  next: "fail.emptyReplyNext",
};

/** A budget stop by which limit it hit: the runtime's reason names it (tqa-core runner). */
const BUDGET_COPY: Readonly<Record<string, Failure>> = {
  "budget.output_tokens": {
    reason: "fail.outputTokens",
    next: "fail.outputTokensNext",
  },
  "budget.wall_clock": { reason: "fail.wallClock", next: "fail.continueNext" },
  "the run's step budget was reached": {
    reason: "fail.steps",
    next: "fail.continueNext",
  },
  "context window exceeded": {
    reason: "fail.contextWindow",
    next: "fail.contextWindowNext",
  },
  // The route's window isn't set, so only a guessed one was there to fill (CORE-U-096, WEB-U-546).
  "context window exceeded, window not set": {
    reason: "fail.contextWindow",
    next: "fail.contextWindowUnsetNext",
  },
};

/**
 * A model call the gateway refused by itself (GW-I-147): its relay marks the refusal (X-TQA-Gateway-Error), and the
 * runtime puts the code first in the run's reason as "gateway.<code> <status>". The provider said nothing, so the
 * gateway's words replace "The provider said". Every code the model relay answers by itself, from the gateway's
 * relay (endpoint, request, rate, throttle, forward).
 */
const GATEWAY_COPY: Readonly<Record<string, Failure>> = {
  unauthorized: {
    reason: "fail.gwUnauthorized",
    next: "fail.gwUnauthorizedNext",
  },
  forbidden: { reason: "fail.gwForbidden", next: "fail.gwForbiddenNext" },
  not_found: { reason: "fail.gwNotFound", next: "fail.gwNotFoundNext" },
  invalid_request: { reason: "fail.gwInvalid", next: "fail.internalNext" },
  body_too_large: {
    reason: "fail.contextWindow",
    next: "fail.contextWindowNext",
  },
  rate_limited: {
    reason: "fail.gwRateLimited",
    next: "fail.gwRateLimitedNext",
  },
  restarting: { reason: "fail.restarting", next: "fail.againNext" },
  store_unavailable: { reason: "fail.gwStore", next: "fail.againNext" },
  secret_unavailable: { reason: "fail.gwSecret", next: "fail.gwSecretNext" },
  key_use_unrecorded: {
    reason: "fail.keyUnrecorded",
    next: "fail.keyUnrecordedNext",
  },
  // Where to look is said: the Models page's check names the reason (the GA check of 18.3.2, 2 Dec 2026, where the
  // first person, an administrator, was told to ask an administrator; WEB-U-561).
  upstream_unavailable: {
    reason: "fail.gwUpstream",
    next: "fail.gwUpstreamCheckNext",
  },
  // It compressed its answer unasked: trying again rarely helps, another model does (WEB-U-782).
  upstream_compressed: {
    reason: "fail.gwCompressed",
    next: "fail.gwCompressedNext",
  },
  timeout: { reason: "fail.gwTimeout", next: "fail.gwUpstreamNext" },
  configuration: {
    reason: "fail.gwConfiguration",
    next: "fail.gwConfigurationNext",
  },
};
/** A gateway code this page has no words for: still our server's refusal, never the provider's. */
const GATEWAY_UNKNOWN: Failure = {
  reason: "fail.gwRefused",
  next: "fail.internalNext",
};

/**
 * Why the model ended a run, by the kind of error the runtime recorded, never by the server's words (WEB-U-780; found
 * on 25 Dec 2026: an overloaded server, a rate limit and a broken answer all read as a refused request).
 */
const TROUBLE: Failure = {
  reason: "fail.modelTrouble",
  next: "fail.laterOrModelNext",
};
const LIMITED: Failure = {
  reason: "fail.modelLimited",
  next: "fail.laterOrModelNext",
};
/** It did answer: the answer broke off, or couldn't be read. */
const BROKEN: Failure = {
  reason: "fail.answerBroken",
  next: "fail.againOrModelNext",
};
/** The task's own way to the agent's server: a model server that is away or silent has a gateway code instead. */
const LINK: Failure = { reason: "fail.ownLink", next: "fail.internalNext" };
const NO_ACCESS: Failure = {
  reason: "fail.modelAccess",
  next: "fail.modelAccessNext",
  admin: "fail.modelAccessAdminNext",
};
/** The agent refused by itself to send these two: the provider was never asked. */
const TOO_MANY_TOOLS: Failure = {
  reason: "fail.tooManyTools",
  next: "fail.tooManyToolsNext",
  admin: "fail.tooManyToolsAdminNext",
};
const SETTINGS: Failure = {
  reason: "refuse.modelSettings",
  next: "refuse.modelSettingsNext",
  admin: "fail.modelCheckAdminNext",
};
/** The server refused this very request: the same one is refused again, so waiting doesn't help. */
const REQUEST: Failure = {
  reason: "run.providerError",
  next: "fail.gwForbiddenNext",
  admin: "fail.modelCheckAdminNext",
};
/** It held the line open for minutes without a word; a model that thinks unseen needs more time (WEB-U-957). */
const NO_WORD: Failure = {
  reason: "fail.noFirstWord",
  next: "fail.laterOrModelNext",
  admin: "fail.noFirstWordAdminNext",
};
const MODEL_COPY: Readonly<Record<string, Failure>> = {
  unavailable: TROUBLE,
  rate_limited: LIMITED,
  stream_cut: BROKEN,
  malformed: BROKEN,
  tool_args_invalid: BROKEN,
  tool_args_cut: BROKEN,
  stream_limit: BROKEN,
  body_too_large: BROKEN,
  io: LINK,
  timeout: LINK,
  no_first_word: NO_WORD,
  tool_catalog_limit: TOO_MANY_TOOLS,
  registry: SETTINGS,
  unsupported_protocol: SETTINGS,
  protocol: REFUSED,
};

/**
 * The words of a server that refuses a conversation longer than its context (vLLM, llama.cpp, Ollama, OpenAI, Anthropic,
 * Gemini). They count only for a refused request, and only when they name the conversation, its context or its tokens: "array too
 * long" is about something else, which a new task has too.
 */
const TOO_LONG =
  /context[ _](length|window|size|limit)|(prompt|input|conversation) (is )?too long|too long.*tokens|too many (input )?tokens|(prompt|input).*token.*exceeds?|maximum (model|prompt) length|reduce the length of the (messages|prompt|input)/i;

/** A failed model call's copy by its kind: the runtime's code, then the HTTP status ("http 529"). */
function modelFailure(
  reason: string,
  provider: string | null | undefined,
): Failure | null {
  const [kind = ""] = reason.split(/[ :]/, 1);
  const status = Number(/ (\d{3})$/.exec(reason)?.[1] ?? 0);
  const refused = status === 400 || status === 422 || kind === "protocol";
  if (status === 413 || (refused && provider && TOO_LONG.test(provider)))
    return BUDGET_COPY["context window exceeded"] ?? null;
  const known = MODEL_COPY[kind];
  if (known) return known;
  if (status === 429) return LIMITED;
  if (status === 408 || status >= 500) return TROUBLE;
  if (status === 401 || status === 403) return NO_ACCESS;
  return status >= 400 ? REQUEST : null;
}

/** The plain words for a failure, or null for a code this web doesn't know. */
export function knownFailure(
  code: string,
  reason: string,
  provider?: string | null,
): Failure | null {
  const gateway = code === "provider_error" ? gatewayCode(reason) : null;
  if (gateway) return GATEWAY_COPY[gateway] ?? GATEWAY_UNKNOWN;
  if (code === "budget" && gatewayCode(reason) === "team_budget")
    return TEAM_BUDGET;
  if (code === "budget" && gatewayCode(reason) === "team_budget_helpers")
    return TEAM_BUDGET_HELPER;
  if (code === "budget" && gatewayCode(reason) === "channel_budget")
    return CHANNEL_BUDGET;
  if (code === "budget")
    return BUDGET_COPY[reason] ?? FAILURE_COPY.budget ?? null;
  if (code === "reply_cut" && reason.startsWith(THINKING_CUT))
    return reason.endsWith(THINKING_WINDOW) ? THINKING_NARROWED : THINKING;
  if (code === "provider_error" && /^empty_response(:|$)/.test(reason))
    return EMPTY_REPLY;
  return (
    (code === "provider_error" ? modelFailure(reason, provider) : null) ??
    FAILURE_COPY[code] ??
    null
  );
}

/** Whether the page has words for a gateway code (failureCode shows the code of one it doesn't). */
const gatewayKnown = (code: string) => code in GATEWAY_COPY;

provideTable({ knownFailure, gatewayKnown });
