"use client";

import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef } from "react";

import { api } from "../api/client";
import { useT } from "../i18n/I18nProvider";
import { formatDuration } from "../i18n/message";
import type { MessageKey, Translate } from "../i18n/translate";
import type { TimedLine } from "../teams/TeamOnPage";
import type { RunRecord, ScreenNoticeView } from "../transcript/types";
import "./catalogue";

/**
 * The words of one screen notice (ADR-0039 §6): who took over and for how long, never what was typed; the browser's
 * sign-out, or why it may not have happened.
 */
export function screenNoticeWords(
  notice: ScreenNoticeView,
  t: Translate,
): string {
  switch (notice.kind) {
    case "screen.taken_over":
      return t("screen.noticeTakenOver");
    case "screen.signed_out":
      return t("screen.signedOut");
    // The task's switch (ADR-0039 §6, amended for 18.0): the sign-in outlives the run, or stops doing so.
    case "screen.sign_in_kept":
      return t("screen.noticeSignInKept");
    case "screen.sign_in_released":
      return t("screen.noticeSignInReleased");
    // An administrator stopped the task's sandbox from the Sandboxes page (the design note of 17 Nov 2026): the task
    // keeps its files, and the next message starts a new one: its person's, or a watcher's that ended with it (WEB-U-936).
    case "sandbox.stopped":
      return t("screen.noticeSandboxStopped");
    // It clears the browser only; whether it couldn't or never confirmed, its sign-ins may remain (WEB-U-259).
    case "screen.sign_out_failed":
      return t(
        notice.reason === "not_cleared"
          ? "screen.signOutNotCleared"
          : "screen.signOutUnconfirmed",
      );
    case "screen.handed_back": {
      // A restart cut the Take over short: how long it was held isn't known, so no time (WEB-U-279).
      if (notice.ended === "restart")
        return t("screen.noticeHandedBackRestart");
      const seconds = Math.max(0, Math.round(notice.seconds ?? 0));
      const time =
        seconds < 60
          ? formatDuration(seconds, "second", t.locale)
          : t("screen.minutes", { minutes: Math.round(seconds / 60) });
      return t(handedBackKey(notice), { time });
    }
  }
}

/**
 * The sentence for how a Take over ended (ADR-0039 §6, amended 19 Dec 2026; WEB-U-656), from the side that ended it.
 * A notice stored before 18.6.0 (`socket_closed`) blames no page, its cause unknown; a desktop that ended is never
 * "its page closed". A why or cause this page doesn't know reads as the plain stop, or as a hand-back.
 */
function handedBackKey(notice: ScreenNoticeView): MessageKey {
  switch (notice.ended) {
    case "socket_closed":
      return "screen.noticeHandedBackClosed";
    case "page_closed":
      return "screen.noticeHandedBackPageClosed";
    case "access_changed":
      return "screen.noticeHandedBackAccess";
    case "bridge_lost":
      return "screen.noticeHandedBackBridgeLost";
    case "newer":
      return "screen.noticeHandedBackNewer";
    case "sandbox_ended":
      if (notice.why === "lost") return "screen.noticeHandedBackLost";
      if (notice.why === "environment_changed")
        return "screen.noticeHandedBackEnvironment";
      return "screen.noticeHandedBackStopped";
    default:
      return "screen.noticeHandedBack";
  }
}

/**
 * Whether the desktop's browser may still hold a sign-in, so clearing it can matter (ADR-0039 §6, amended 10 Dec 2026;
 * WEB-U-476). Since 18.4.0 a run's end leaves the browser as it is, so a sign-in made by the agent in a run or by a
 * person in a Take over lasts until the browser is cleared. It may remain when anything has used the browser since it
 * was last cleared: a run that was going or started after the clear, or a Take over or hand-back after it. A clear is
 * Sign out everywhere, or the task's switch turned off: between runs that empties at once, during a run at that run's
 * end, unless the switch went on again first. When the page can't tell (the stored notices not read), it says it may:
 * a clear not offered when needed is worse than one offered when not. A list cut by the gateway can only lose clears,
 * which errs the same way, as does a new desktop, whose browser is empty though the page can't know.
 */
export function signInMayRemain(
  notices: readonly ScreenNoticeView[] | null,
  runs: Readonly<Record<string, Pick<RunRecord, "startedAt" | "finishedAt">>>,
): boolean {
  if (notices === null) return true;
  if (takenOver(notices)) return true;
  const cleared = clearedAt(notices, Object.values(runs));
  return (
    notices.some(
      (notice) =>
        (notice.kind === "screen.taken_over" ||
          notice.kind === "screen.handed_back") &&
        Date.parse(notice.at) > cleared,
    ) ||
    Object.values(runs).some(
      (run) => run.finishedAt === null || Date.parse(run.finishedAt) > cleared,
    )
  );
}

/** When the browser was last emptied, as the notices and the runs tell it; -Infinity when never. */
function clearedAt(
  notices: readonly ScreenNoticeView[],
  runs: readonly Pick<RunRecord, "startedAt" | "finishedAt">[],
): number {
  let latest = -Infinity;
  for (const notice of notices) {
    const at = Date.parse(notice.at);
    if (notice.kind === "screen.signed_out") {
      latest = Math.max(latest, at);
    } else if (notice.kind === "screen.sign_in_released") {
      const during = runs.find(
        (run) =>
          Date.parse(run.startedAt) <= at &&
          (run.finishedAt === null || Date.parse(run.finishedAt) > at),
      );
      if (during === undefined) {
        latest = Math.max(latest, at);
      } else if (during.finishedAt !== null) {
        const end = Date.parse(during.finishedAt);
        const keptAgain = notices.some(
          (later) =>
            later.kind === "screen.sign_in_kept" &&
            Date.parse(later.at) > at &&
            Date.parse(later.at) <= end,
        );
        if (!keptAgain) latest = Math.max(latest, end);
      }
    }
  }
  return latest;
}

/**
 * Whether the person handed the desktop back and nothing has run since, so the agent waits for a message (ADR-0039 §6):
 * the latest Take over or hand-back is a hand-back the person made (a restart's isn't theirs), and no run started after
 * it. Read from the notices, so it holds after a reload or with the panel reopened (a UX review before 17.0). False
 * until the stored notices are read.
 */
export function waitsAfterHandBack(
  notices: readonly ScreenNoticeView[] | null,
  runs: Readonly<Record<string, Pick<RunRecord, "startedAt">>>,
): boolean {
  if (notices === null) return false;
  const last = notices
    .filter(
      (notice) =>
        notice.kind === "screen.taken_over" ||
        notice.kind === "screen.handed_back",
    )
    .at(-1);
  if (last?.kind !== "screen.handed_back" || last.ended === "restart")
    return false;
  const back = Date.parse(last.at);
  return !Object.values(runs).some((run) => Date.parse(run.startedAt) > back);
}

const key = (notice: ScreenNoticeView) => `${notice.kind}-${notice.at}`;

/**
 * Whether the task is taken over now: its latest Take over has no hand-back after it. The gateway holds every message
 * until the hand-back (ADR-0039 §6), so the composer says that, not "when the agent finishes".
 */
export function takenOver(notices: readonly ScreenNoticeView[]): boolean {
  const last = notices
    .filter(
      (notice) =>
        notice.kind === "screen.taken_over" ||
        notice.kind === "screen.handed_back",
    )
    .at(-1);
  return last?.kind === "screen.taken_over";
}

const saysWho = (notices: readonly ScreenNoticeView[]) =>
  notices.some(
    ({ kind }) => kind === "screen.taken_over" || kind === "screen.handed_back",
  );

/**
 * A desktop task's screen notices as quiet lines among its turns, placed by time as the team's are (WEB-U-245): the
 * stored ones, read when the page opens and again after the stream comes back, and the live ones as they arrive
 * (PROTO-U-038), each once.
 */
export function useScreenLines({
  conversationId,
  desktop,
  notices,
  live,
  connection,
}: {
  conversationId: string;
  /** A desktop's task, whose screen says things as it goes. */
  desktop: boolean;
  /** The task's own read says it has notices to read (`screen_notices`, as an administrator's stop leaves). */
  notices: boolean;
  live: readonly ScreenNoticeView[];
  connection: string;
}): {
  lines: TimedLine[];
  /** Null until the stored notices are read, unless a live one says it. */
  takenOver: boolean | null;
  /** Every notice, stored and live, oldest first; null until the stored ones are read. */
  notices: readonly ScreenNoticeView[] | null;
} {
  const t = useT();
  const stored = useQuery({
    queryKey: ["screen-notices", conversationId],
    queryFn: ({ signal }) => api.screenNotices(conversationId, signal),
    // Read only when there is one (WEB-U-496): a desktop's task, a task whose own read says it has one (an
    // administrator's stop of its sandbox), or one that has just arrived live. Every other task asks for none.
    enabled: desktop || notices || live.length > 0,
    retry: false,
  });
  // Back after a drop: what was said while away is read again.
  const was = useRef(connection);
  const { refetch } = stored;
  useEffect(() => {
    if (was.current === "reconnecting" && connection === "live") void refetch();
    was.current = connection;
  }, [connection, refetch]);
  const items = stored.data?.items;
  const read = stored.isSuccess;
  return useMemo(() => {
    const all = new Map<string, ScreenNoticeView>();
    for (const notice of [...(items ?? []), ...live])
      all.set(key(notice), notice);
    // By time, not by text: RFC 3339 fractions vary in length ("10:00:00Z" is before "10:00:00.5Z").
    const notices = [...all.values()].sort(
      (a, b) => Date.parse(a.at) - Date.parse(b.at),
    );
    return {
      takenOver: read || saysWho(live) ? takenOver(notices) : null,
      notices: read ? notices : null,
      lines: notices.map((notice) => ({
        key: `screen-${key(notice)}`,
        at: notice.at,
        node: (
          <p className="transcript-notice type-small muted">
            {screenNoticeWords(notice, t)}
          </p>
        ),
      })),
    };
  }, [items, live, t, read]);
}
