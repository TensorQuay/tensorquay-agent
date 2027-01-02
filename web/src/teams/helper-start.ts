import type { Translate } from "../i18n/translate";
import type { Conversation } from "../protocol/generated/api";

// Its words travel with the team's parts, which a task without a team never loads (WEB-U-014).
import "./catalogue";

/** What became of a helper that hasn't worked yet (WEB-U-969): the header's word, the empty page's line, the box. */
export type HelperStart = {
  word: string;
  tone: "info" | "danger";
  line: string;
  /** Why nothing can be sent to it now; null while a message reaches it. */
  locked: string | null;
  /** It changes by itself: the page reads the task again. */
  moves: boolean;
};

const WAYS = {
  copying: "team.startCopying",
  starting: "team.startStarting",
  copy_failed: "team.startCopyFailed",
  copy_too_large: "team.startCopyTooLarge",
  copy_restart: "team.startCopyRestart",
  no_brief: "team.startNoBrief",
} as const;

/**
 * The gateway says it while the helper has no history at all (GW-I-872). Without it a helper that failed has lost its
 * environment before its first turn: a message starts it, with its brief first (GW-I-842), so its box stays. Once its team has
 * ended nobody sends a brief any more, and the helper is an ordinary task, if its files ever came.
 */
export function helperStart(
  place: Conversation["team"],
  t: Translate,
): HelperStart | null {
  if (place?.role !== "member") return null;
  const { start } = place;
  if (
    place.state !== "running" &&
    (start === "no_brief" || (!start && place.helper_state === "failed"))
  )
    return {
      word: t("team.startFailedWord"),
      tone: "danger",
      line: t("team.startTeamEnded"),
      locked: null,
      moves: false,
    };
  if (!start)
    return place.helper_state === "failed"
      ? {
          word: t("team.startFailedWord"),
          tone: "danger",
          line: t("team.startNoEnvironment"),
          locked: null,
          moves: false,
        }
      : null;
  const line = t(WAYS[start]);
  if (start === "copying")
    return {
      word: t("team.startCopyingWord"),
      tone: "info",
      line,
      locked: t("team.startCopyingLocked"),
      moves: true,
    };
  if (start === "starting")
    return {
      word: t("run.starting"),
      tone: "info",
      line,
      locked: null,
      moves: true,
    };
  return {
    word: t("team.startFailedWord"),
    tone: "danger",
    line,
    locked: t("team.startFailedLocked"),
    moves: false,
  };
}
