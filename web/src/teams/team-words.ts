import type { Tone } from "../conversations/lead-count";
import { formatNumber } from "../i18n/message";
import type { MessageKey, Translate } from "../i18n/translate";

import type { HelperState, HelperView, TeamView } from "./team-view";
import { isUnlimited } from "./unlimited";
import "./catalogue";

export type { Tone } from "../conversations/lead-count";

const STATES: Readonly<Record<HelperState, { key: MessageKey; tone: Tone }>> = {
  working: { key: "team.helperWorking", tone: "info" },
  waiting_lead: { key: "team.helperWaitingLead", tone: "muted" },
  queued: { key: "team.helperQueued", tone: "muted" },
  stuck: { key: "team.helperStuck", tone: "danger" },
  done: { key: "team.helperDone", tone: "success" },
  stopped: { key: "team.helperStopped", tone: "muted" },
  failed: { key: "team.helperFailed", tone: "danger" },
  unknown: { key: "team.helperUnknown", tone: "muted" },
};

export function helperWorkspaceWords(
  workspace: HelperView["workspace"],
  t: Translate,
) {
  if (workspace === "own_copy") return t("team.ownCopy");
  if (workspace === "my_files") return t("team.onLeadFiles");
  return null;
}

/** A helper's state in words and its tone (UI-GUIDELINES §13b); never a blank, whatever the gateway sent. */
export function helperStateWords(
  helper: Pick<HelperView, "state" | "position" | "reason" | "workspace">,
  t: Translate,
): { words: string; tone: Tone } {
  const { key, tone } = STATES[helper.state] ?? STATES.unknown;
  if (helper.state !== "queued") return { words: t(key), tone };
  switch (helper.reason) {
    case "desktop_sessions":
      return { words: t("run.desktopSessions"), tone };
    case "own_limit":
      return { words: t("run.ownLimit"), tone };
    case "own_sandbox":
    // It has its place, and its first turn is on its way (WEB-U-924).
    case "starting":
      return { words: t("run.starting"), tone };
    // The task's own sentence promises "your message", and a helper has none from the person (WEB-U-923).
    case "environment_build":
      return { words: t("team.helperPreparing"), tone };
    case "workspace":
      return {
        words: t(
          helper.workspace === "my_files"
            ? "run.teamTurnHelper"
            : "run.workspace",
        ),
        tone,
      };
  }
  // A missing or unfamiliar reason uses the older server's position and workspace (WEB-U-393).
  if (helper.position !== undefined)
    return {
      words: t("team.helperQueuedPlace", {
        ahead: Math.max(helper.position - 1, 0),
      }),
      tone,
    };
  if (helper.reason !== "slot" && helper.workspace === "my_files")
    return { words: t("run.teamTurnHelper"), tone };
  return { words: t(key), tone };
}

const MINUTE_MS = 60_000;

/**
 * What a helper's current step is doing, in words, from its tool (WEB-U-221); never a tool's name. Keyed by tool name
 * (the runtime's built-ins and team tools), not by error code, so it is a Map rather than the codes' Record that
 * api-parity checks against the documents.
 */
const DOING = new Map<string, MessageKey>([
  ["shell", "team.doingCommand"],
  ["read_file", "team.doingReadFile"],
  ["write_file", "team.doingWriteFile"],
  ["edit_file", "team.doingWriteFile"],
  ["grep", "team.doingSearch"],
  ["glob", "team.doingSearch"],
  ["fetch_url", "team.doingWeb"],
  ["read_notes", "team.doingNotes"],
  ["write_notes", "team.doingNotes"],
  ["send_to_lead", "team.doingWriteLead"],
  ["wait_for_lead", "team.doingReadLead"],
]);

/**
 * A working helper's current step and how long it has taken, as one line ("Running a command for 3 minutes"); null
 * for a helper that isn't working or whose step isn't known.
 */
export function helperDoing(
  helper: Pick<HelperView, "state" | "activity">,
  now: number,
  t: Translate,
): string | null {
  if (helper.state !== "working" || !helper.activity) return null;
  const { tool, since } = helper.activity;
  const doing = t(
    tool === null
      ? "team.doingThinking"
      : (DOING.get(tool) ?? "team.doingTool"),
  );
  const minutes = Math.floor((now - Date.parse(since)) / MINUTE_MS);
  return Number.isFinite(minutes) && minutes >= 1
    ? t("team.doingFor", { doing, minutes })
    : doing;
}

/** A helper's share of the team's work so far, as a whole percent of what the team has used; null before any use. */
export function helperShare(
  helper: Pick<HelperView, "tokens">,
  spent: number,
): number | null {
  if (helper.tokens === undefined || spent <= 0) return null;
  return Math.min(100, Math.round((helper.tokens / spent) * 100));
}

/**
 * How a team that no longer runs ended, in the strip's place for the budget and the time left (a UX review
 * before 17.0): an ended team has no time left to count, so it says how it ended and what share of the budget it used.
 * Null while it runs.
 */
export function endedLine(
  team: Pick<TeamView, "state" | "stopReason" | "budget">,
  t: Translate,
): { short: string; exact: string } | null {
  if (team.state === "running") return null;
  const { tokens, spent } = team.budget;
  const unlimited = isUnlimited(tokens);
  const share = tokens > 0 ? (spent / tokens) * 100 : 100;
  const exact = unlimited
    ? t("team.tokensUsed", { count: spent })
    : t("team.budgetExact", {
        percent: formatNumber(Math.floor(share * 10) / 10, t.locale),
      });
  if (team.state === "stopping")
    return { short: t("team.stripStopping"), exact };
  const short =
    team.stopReason === "budget"
      ? t("team.stripEndedBudget")
      : unlimited
        ? t("team.stripEndedTokens", {
            reason: team.stopReason ?? "stopped",
            count: spent,
          })
        : t("team.stripEnded", {
            reason: team.stopReason ?? "stopped",
            percent: Math.min(100, Math.floor(share)),
          });
  return { short, exact };
}

/**
 * The team's budget and time in one quiet line, and the exact figures for its tooltip and the All helpers sheet (§13b):
 * the share used to one decimal and the time the team ends, never tokens ("the word 'tokens' never appears"). Both
 * round down, so "100%" shows only once the budget is spent. The line's share stops at 100 %; the exact one may pass
 * it by the calls in flight (ADR-0034's S6 contract), which is true. An unlimited team has no share: the tokens used stand
 * in its place, and no meter (18.6.7).
 */
export function budgetLine(
  team: Pick<TeamView, "budget" | "deadlineAt">,
  now: number,
  t: Translate,
): { short: string; percent: number | null; exact: string } {
  const { tokens, spent } = team.budget;
  const unlimited = isUnlimited(tokens);
  const share = tokens > 0 ? (spent / tokens) * 100 : 100;
  const percent = unlimited ? null : Math.min(100, Math.floor(share));
  const used =
    percent === null
      ? t("team.tokensUsed", { count: spent })
      : t("team.budgetUsed", { percent });
  const exactShare = unlimited
    ? used
    : t("team.budgetExact", {
        percent: formatNumber(Math.floor(share * 10) / 10, t.locale),
      });
  if (team.deadlineAt === null)
    return { short: used, percent, exact: exactShare };
  const ends = Date.parse(team.deadlineAt);
  const left = Math.floor((ends - now) / MINUTE_MS);
  const time =
    left <= 0
      ? t("team.noTimeLeft")
      : left < 60
        ? t("team.minutesLeft", { minutes: left })
        : t("team.timeLeft", {
            hours: Math.floor(left / 60),
            minutes: left % 60,
          });
  const at = t("team.endsAt", {
    time: new Intl.DateTimeFormat(t.locale, { timeStyle: "short" }).format(
      new Date(ends),
    ),
  });
  return {
    short: `${used} · ${time}`,
    percent,
    exact: `${exactShare} · ${at}`,
  };
}
