import { memo, type ReactNode, Suspense, useState } from "react";

import { useT } from "../i18n/I18nProvider";
import type { Going } from "../left-out/go-back";
import type { Parts } from "../left-out/parts";
import { part } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";

import { loadedTurns, preloadTurns } from "./turns-loader";
import type { ChangedFiles, Transcript } from "./types";

/** What the transcript view renders: a transcript and what its turns may open or send. */
export type TranscriptViewProps = {
  transcript: Transcript;
  /** A Desktop task's step words are still on their way: its desktop steps have a line without words (WEB-U-754). */
  wordsWait?: boolean;
  /** The task, for a sent picture's bytes (WEB-U-464). */
  conversationId?: string;
  templateNames?: Readonly<Record<string, string>>;
  /** Files each run changed, from its recorded changes (use-changed-files); absent ones use the tool count. */
  changedFiles?: ChangedFiles;
  /** Reads a run's changes again, when they couldn't be read (WEB-U-824). */
  onReadChanges?: (run: string) => Promise<void>;
  /** Opens the files panel on its Changes tab (a finished turn's "Open changes"). */
  onOpenChanges?: () => void;
  /** Puts a follow-up in the message box. */
  onFollowUp?: (text: string) => void;
  /** Shows a file this task wrote in the files panel. */
  onOpenFile?: (path: string, from?: { wide: boolean }) => void;
  /** Who is reading, by user id: a host key's name and "Add a key" show only to the run's sender (ADR-0037 §2). */
  viewer?: string | null;
  /**
   * Lines from outside the turns, in time order (an agent team's log, WEB-U-222): each before the first turn whose
   * run started after it, the rest after the last turn. A turn without a run yet comes after every line.
   */
  lines?: readonly Line[];
  /** The last turn's next step when it failed and its helpers will wake it (a lead's, WEB-U-401). */
  failedNext?: string | null;
  /** How many watchers run while the last run stands as failed: they go on past its time limit (WEB-U-967). */
  watching?: number;
  /** The reader is an administrator: a failed turn says the step only they can take (WEB-U-780). */
  admin?: boolean;
  /** What the person left out of the task (ADR-0048): each part is one line in its place (WEB-U-737). */
  leftOut?: Parts;
  /** Going on from an earlier point, and bringing back (WEB-U-755); null for who may not. */
  going?: Going | null;
};

/**
 * The transcript, memoised: typing in the message box re-renders the task's page, and with it every turn, unless its
 * props are unchanged (WEB-U-151). The turns' renderers and their copy load with the first turn (WEB-U-473): a task
 * without one never downloads them, and once loaded they render in the same pass as before.
 */
export const TranscriptView = memo(function TranscriptView(
  props: TranscriptViewProps,
) {
  const empty =
    props.transcript.items.length === 0 && !(props.lines && props.lines.length);
  if (empty && !loadedTurns())
    return <div className="transcript-items" data-testid="transcript" />;
  return <Turns {...props} />;
});

/**
 * The turns, drawn in one way for as long as they stand: with their code when it was here at first, else waiting for it. A
 * change of way would draw them all anew, losing the focus in them and what a press had begun (WEB-U-823).
 */
function Turns(props: TranscriptViewProps) {
  const t = useT();
  const [loaded] = useState(loadedTurns);
  if (loaded) return <loaded.TranscriptTurns {...props} />;
  return (
    <Suspense fallback={<Skeleton label={t("turn.loading")} />}>
      <LazyTurns {...props} />
    </Suspense>
  );
}
const LazyTurns = part(() =>
  preloadTurns().then((module) => module.TranscriptTurns),
);

export type Line = { key: string; at: string; node: ReactNode };

/**
 * Places time-ordered lines among the turns: each before the first turn whose run started at or after it, the rest
 * after the last turn. A turn without a run yet takes none, so the lines before it wait for the next timed turn.
 */
export function placeLines(
  starts: readonly (string | null)[],
  lines: readonly Line[],
): { before: Line[][]; rest: Line[] } {
  let next = 0;
  const before = starts.map((startedAt) => {
    const from = next;
    if (startedAt !== null)
      while (next < lines.length && (lines[next]?.at ?? "") <= startedAt)
        next += 1;
    return lines.slice(from, next);
  });
  return { before, rest: lines.slice(next) };
}

/** Lines that fall between the same two turns, as one list read as one log, never spaced as turns are. */
export function LineRun({ lines }: { lines: readonly Line[] | undefined }) {
  if (!lines?.length) return null;
  return (
    <ul className="transcript-lines">
      {lines.map((line) => (
        <li key={line.key}>{line.node}</li>
      ))}
    </ul>
  );
}
