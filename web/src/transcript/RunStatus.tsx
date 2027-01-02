"use client";

import { useEffect, useState } from "react";

import { useT } from "../i18n/I18nProvider";

import { notSentMessage } from "./action-failure";
import {
  isWorking,
  recoveryAnnouncement,
  runActive,
  runEnded,
  runPresentation,
  type StoredRunStatus,
  type TeamRole,
} from "./run-status";
import type { Transcript } from "./types";

/** Updates elapsed time once per second while work is active; recorded completion never uses a clock. */
/**
 * How the header shows a finished run's "Done" (18.1, WEB-U-495): the header shows no "Done" (decided on 17 Nov 2026), as the
 * transcript's end and the sidebar say it; "hidden" takes the word off the screen and keeps it read, "muted" shows it
 * grey. Hidden or grey is the Product Owner's choice: this one constant, its own test either way.
 */
export const DONE_IN_HEADER: "hidden" | "muted" = "hidden";

type RunWords = {
  transcript: Transcript;
  sending?: boolean;
  failure?: string | null;
  /** A message waits that no run has taken yet: the last run's end is no news, its environment is starting (WEB-U-820). */
  awaited?: boolean;
  /** The task leads a team whose question to its person is open: that is its status, over "Working…" (WEB-U-224). */
  waitingForYou?: boolean;
  /** The task's run status as stored, shown until the stream replays (WEB-U-249). */
  stored?: StoredRunStatus | undefined;
  /** When the task's record was last active: a run started by then ended as `stored` says, also mid-replay (WEB-U-414). */
  storedAt?: string | undefined;
  /** The task's part in a running agent team: its workspace wait is then a turn on the lead's files (WEB-U-393). */
  team?: TeamRole | null;
  /** A lead whose run is over while its team runs: the team layer's words, in Done's place (WEB-U-398). */
  leadWaiting?: string | null;
  /** That lead won't go on by itself: the word is Stopped, as its person has to act (WEB-U-638). */
  leadGaveUp?: boolean;
  /** A lead whose run failed while a helper works waits for its helpers: short and whole words (WEB-U-401). */
  leadCarriesOn?: { short: string; whole: string } | null;
  /**
   * A running team's lead whose team layer hasn't spoken yet (WEB-U-404): its run's end says nothing until the layer's
   * own words arrive; never Done or Failed while the team runs. It said "Waiting…" until 21 Dec 2026: a word it can't
   * yet know may be wrong (a finished lead read it on every load).
   */
  teamPending?: boolean;
  /**
   * A lead whose team its person stopped, its last run started before the stop (WEB-U-413, 17.0's release candidate):
   * that run's end reads Stopped, not Done above "You stopped the team."
   */
  teamStopped?: boolean;
  /**
   * A helper that was stopped before it ran (WEB-U-425, the screenshots of 17.0's release candidate): it reads
   * Stopped, never Ready, as its page says it was stopped before it started.
   */
  helperStopped?: boolean;
  /** A helper that hasn't worked yet: what became of it, never Ready (WEB-U-969). */
  helperStart?: { word: string; tone: string } | null;
};

/** The state's words: the header's short one and its whole, and the sentence that the page says (WEB-U-638). */
function useRunWords({
  transcript,
  failure: unsent = null,
  awaited = false,
  waitingForYou = false,
  stored,
  storedAt,
  team = null,
  leadWaiting = null,
  leadGaveUp = false,
  leadCarriesOn = null,
  teamPending = false,
  teamStopped = false,
  helperStopped = false,
  helperStart = null,
}: RunWords) {
  const [now, setNow] = useState(() => Date.now());
  const working = isWorking(transcript, stored, storedAt);
  // A message refused while the agent works says so on its own card; here the run stays the news, since its person asks
  // first whether it still works, and whether to press Stop (decided on 25 Dec 2026).
  const failure = working ? null : unsent;
  // Said by the run's own words then: which place it waits for, or that it starts.
  const placeless = ["queued", "creating"].includes(transcript.sandbox);
  // How the run ended as the header shows it, so the team's words take Done's or Failed's place on an opened page too
  // (WEB-U-404).
  const ended = runEnded(transcript, stored, storedAt);
  // No history is in yet and the record says the last run is over: an environment that is busy already is at work on the
  // message that waits, and the record's Done is the run's before it (WEB-U-954).
  const endedBefore = ["completed", "failed", "cancelled"].includes(ended);
  // A pending replacement counts down on an idle page too (WEB-U-068).
  const ticking = working || transcript.recovery?.at != null;
  useEffect(() => {
    if (!ticking) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [ticking]);
  const t = useT();
  const announcement = recoveryAnnouncement(transcript, t);
  const shown = runPresentation(transcript, now, t, stored, team, storedAt);
  /** Other words over the run's own, which then says nothing of itself. */
  const over = (
    word: string,
    tone: string,
    rest: Partial<typeof shown> = {},
  ): typeof shown => ({
    label: word,
    word,
    elapsed: null,
    environment: shown.environment,
    tone,
    ...rest,
  });
  let status = shown;
  if (failure)
    status = over(notSentMessage(failure, t), "danger", {
      short: t("run.notSent"),
      environment: null,
      whole: true,
    });
  else if (waitingForYou) status = over(t("team.waitingForYou"), "warn");
  else if (awaited && !placeless && (!working || endedBefore))
    status = over(t("run.starting"), "info");
  else if (!working) {
    if (leadCarriesOn && ended === "failed")
      status = over(leadCarriesOn.whole, "warn", {
        short: leadCarriesOn.short,
      });
    else if ((teamStopped && ended === "completed") || helperStopped)
      status = over(t("run.stopped"), "muted", { whole: true });
    else if (helperStart)
      status = over(helperStart.word, helperStart.tone, {
        whole: helperStart.tone === "danger",
      });
    else if (leadWaiting && ended === "completed")
      status = over(leadWaiting, "muted", {
        short: t(leadGaveUp ? "run.stopped" : "run.waitingShort"),
        whole: leadGaveUp,
        sentence: leadWaiting,
      });
    else if (teamPending && (ended === "completed" || ended === "failed"))
      // No word and nothing announced, in the place a hidden Done takes: nothing jumps when the layer's words come.
      status = over("", "muted");
  }
  return { status, announcement, failure };
}

export function RunStatus({
  done = DONE_IN_HEADER,
  ...words
}: RunWords & {
  /** A finished run's "Done": off the screen (still read) or grey (DONE_IN_HEADER). */
  done?: "hidden" | "muted";
}) {
  const { transcript, sending = false } = words;
  const { stored, storedAt } = words;
  const { status, announcement, failure } = useRunWords(words);
  const t = useT();
  const { word: label, elapsed } = status;
  // A finished run's Done, as runPresentation says it outright: off the screen, or grey (DONE_IN_HEADER). Every other
  // status keeps its word, whatever its tone.
  const finished = !sending && !failure && status.finished === true;
  // The header shows one short word at every width (WEB-U-155): a failure's state alone, a working run without its
  // count. The whole is still read, and in the tooltip.
  const short = sending ? null : (status.short ?? (elapsed ? label : null));
  // The one run mark (17.3): a calm pulse before the words while the run is under way, the same as the sidebar's.
  const active =
    !sending &&
    !failure &&
    (words.awaited || runActive(transcript, stored, storedAt));
  return (
    <div
      className="conversation-status"
      // Never cut: the title gives way completely (WEB-U-638).
      data-whole={(!sending && status.whole) || undefined}
    >
      {active && <span className="run-mark" aria-hidden="true" />}
      <span
        role="group"
        aria-label={t("run.statusLabel")}
        className="type-small"
        data-tone={finished && done === "muted" ? "muted" : status.tone}
        // Shown by the stylesheet in place of the whole at every width (WEB-U-155), never read (the whole is).
        data-short={
          finished && done === "hidden" ? undefined : (short ?? undefined)
        }
        // A long status truncates in a narrow bar; the whole text stays in its tooltip.
        title={
          sending
            ? t("run.sending")
            : (status.took ?? (elapsed ? `${label} · ${elapsed}` : label))
        }
      >
        {/* The whole, off the screen where the short word shows and still read (WEB-U-155). */}
        <span
          role="status"
          aria-live="polite"
          className={
            short || (finished && done === "hidden") ? "sr-only" : undefined
          }
        >
          {sending ? t("run.sending") : label}
          {/* The recovery as its notice gave it: announced once, not on each tick of the visible countdown. */}
          {!sending && announcement && (
            <span className="sr-only">{` · ${announcement}`}</span>
          )}
        </span>
        {!sending && elapsed && (
          <span className="run-elapsed">{` · ${elapsed}`}</span>
        )}
      </span>
    </div>
  );
}

/**
 * The state's sentence on the task's page, in the same words the header reads: the place in the queue, what a team's
 * lead has yet to do, a lost environment (WEB-U-638). A phone's header cut the first and left the last out. The header
 * announces it; here it is text, so it isn't told twice as it changes.
 */
export function RunSentence(words: RunWords) {
  const { status } = useRunWords(words);
  if (words.sending) return null;
  return (
    <>
      {status.sentence && (
        <p className="type-small muted composer-reason run-sentence">
          {status.sentence}
        </p>
      )}
      {status.environment && (
        <p className="type-small muted composer-reason run-sentence environment-status">
          {status.environment}
        </p>
      )}
    </>
  );
}
