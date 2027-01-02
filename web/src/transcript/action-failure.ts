import { ApiError } from "../api/error";
import { english, type MessageKey, type Translate } from "../i18n/translate";

import { type Failure, knownFailure } from "./failure-keys";

/**
 * A failure's sentence: what happened, then what to do (WEB-U-236). The same words the transcript shows for a failed
 * run, so one failure never reads two ways on one page.
 */
export function failureSentence(
  failure: Failure,
  t: Translate = english,
  admin = false,
): string {
  const reason = t((admin && failure.adminReason) || failure.reason);
  // Its copy is still on its way (translate.ts): what to do, never two empty words around a full stop (WEB-U-619).
  if (!reason) return t("failure.retry");
  return t("failure.sentence", {
    reason,
    next: t((admin && failure.admin) || failure.next),
  });
}

/** Uses the same recovery wording in the prompt and the conversation bar. */
export function notSentMessage(
  reason: string | undefined,
  t: Translate = english,
): string {
  return t("failure.notSent", { reason: reason ?? t("failure.retry") });
}

/**
 * The send route's own refusals a person can meet (openapi's POST …/messages), and the request's own failures. Each is
 * what happened and what to do, as a run's failures are.
 */
const REFUSALS: Readonly<Record<string, Failure>> = {
  conversation_deleted: {
    reason: "refuse.taskGone",
    next: "refuse.taskGoneNext",
  },
  not_found: { reason: "refuse.taskGone", next: "refuse.taskGoneNext" },
  workspace_not_ready: {
    reason: "refuse.workspaceNotReady",
    next: "refuse.waitThenSendNext",
  },
  // Its copy failed: waiting never helps (GW-I-628).
  workspace_copy_failed: {
    reason: "refuse.copyFailed",
    next: "refuse.copyFailedNext",
  },
  // A helper that failed before its brief reached it would work without it (GW-I-873).
  helper_not_started: {
    reason: "refuse.helperNotStarted",
    next: "refuse.helperNotStartedNext",
  },
  // The person's own waiting messages fill the task, not another run (GW-I-627).
  messages_waiting: {
    reason: "refuse.messagesWaiting",
    next: "refuse.messagesWaitingNext",
  },
  workspace_busy: {
    reason: "refuse.workspaceBusy",
    next: "refuse.workspaceBusyNext",
  },
  workspace_edit_required: {
    reason: "refuse.workspaceEdit",
    next: "refuse.workspaceEditNext",
  },
  body_too_large: { reason: "refuse.tooLong", next: "refuse.tooLongNext" },
  unauthorized: { reason: "refuse.signedOut", next: "refuse.signedOutNext" },
  session_required: {
    reason: "refuse.signedOut",
    next: "refuse.signedOutNext",
  },
  forbidden: { reason: "refuse.forbidden", next: "refuse.forbiddenNext" },
  idempotency_key_reused: {
    reason: "refuse.alreadySent",
    next: "refuse.alreadySentNext",
  },
  invalid_request: {
    reason: "refuse.unreadable",
    next: "refuse.reloadSendNext",
  },
  attachment_missing: {
    reason: "refuse.attachment",
    next: "refuse.attachmentNext",
  },
  template_unavailable: {
    reason: "refuse.environment",
    next: "refuse.environmentNext",
  },
  // The task's files are in a microVM: sending it again never helps, another environment does.
  desktop_needs_docker: {
    reason: "refuse.desktopDocker",
    next: "refuse.desktopNext",
  },
  // A message kept back because its environment can't leave out what the person chose (ADR-0048).
  runtime_too_old: { reason: "refuse.tooOld", next: "refuse.tooOldNext" },
  profile_unusable: { reason: "refuse.profile", next: "refuse.profileNext" },
  model_settings_invalid: {
    reason: "refuse.modelSettings",
    next: "refuse.modelSettingsNext",
  },
  model_gone: { reason: "refuse.modelGone", next: "refuse.modelGoneNext" },
  network: { reason: "refuse.network", next: "refuse.checkArrivedNext" },
  timeout: { reason: "refuse.timeout", next: "refuse.checkArrivedNext" },
};

/** A new task that asked for a Desktop where none runs: not "a Desktop in a new task", which is what was just refused. */
export const NO_DESKTOP_HERE: Failure = {
  reason: "refuse.desktopNone",
  next: "refuse.environmentNext",
};

/** A code this page doesn't know: still what to do, never a bare "something went wrong". */
const UNKNOWN: Failure = {
  reason: "refuse.unknown",
  next: "refuse.unknownNext",
};

/**
 * Server diagnostics stay off the page; the stable code selects the words. A send refusal has its own; any protocol
 * error code has the run's (failure-keys.ts, typed and tested against the protocol); anything else is UNKNOWN.
 */
export function actionFailure(code: string): Failure {
  return (
    REFUSALS[code] ??
    knownFailure(code, "") ??
    // A start's cause that is newer than this page: nothing was refused, its environment didn't start (WEB-U-887).
    (code.startsWith("start_") ? knownFailure("sandbox_failed", "") : null) ??
    UNKNOWN
  );
}

/**
 * A storage quota notice's sentence: the workspace over quota while the run goes on (retryable), or past the
 * margin so the run stopped; the task's saved state over quota (an administrator must act). Null for any other code.
 */
export function quotaKey(code: string, retryable: boolean): MessageKey | null {
  if (code === "workspace_quota")
    return retryable ? "quota.workspaceOver" : "quota.workspaceStopped";
  return code === "state_quota" ? "quota.stateStopped" : null;
}

/**
 * The reason a request failed, in the reader's language; local errors keep their own (already web-owned) copy. A server
 * error that isn't the gateway's own, such as a proxy's while the gateway restarts, refused nothing: the message may
 * have arrived, as after a lost connection (WEB-U-622).
 */
export function requestFailureMessage(
  error: Error,
  t: Translate = english,
): string {
  if (!(error instanceof ApiError)) return error.message;
  const { status, code } = error;
  return failureSentence(
    actionFailure(
      status >= 500 && code === "invalid_response" ? "network" : code,
    ),
    t,
  );
}

/**
 * What the page says of a Stop or a Stop and send now that the gateway refused: the agent may still be at work, never a
 * bare "Something went wrong" (WEB-U-796). Without an answer, or with a server's trouble, the error says its own.
 */
export function notStopped(
  { name, error }: { name: MessageKey; error: Error },
  t: Translate,
): Error | string {
  return error instanceof ApiError &&
    error.status >= 400 &&
    error.status < 500 &&
    error.code !== "rate_limited"
    ? t("run.notStopped", { action: t(name) })
    : error;
}
