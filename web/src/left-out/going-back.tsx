import {
  Suspense,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type Ref,
} from "react";
import { createPortal } from "react-dom";

import type { Transcript } from "../transcript/types";
import { OpenedBoundary } from "../ui/PanelBoundary";
import { part } from "../ui/part";

import { heardBack } from "./box";
import type { GoBack, Going, Landing, Point } from "./go-back";
import type { Parts } from "./parts";

// The question before a part of the task is left out (ADR-0048): loaded as it is asked.
const GoBackDialog = part(() =>
  import("./GoBackDialog").then(({ GoBackDialog }) => GoBackDialog),
);

/** What the turns' buttons ask the layer for. */
export type Layer = Pick<GoBack, "ask" | "done">;

/**
 * Going on from an earlier point, and bringing back (ADR-0048), for the turns' buttons and the parts they load; null for
 * who may not. It comes with the turns, off a task page's first scripts (WEB-U-014): a task without one has nothing to go
 * back to. The same object until what the page lends it changes.
 */
export function useGoBack(
  going: Going | null,
  layer: { current: Layer | null },
): GoBack | null {
  return useMemo(() => {
    if (!going) return null;
    const { task, page } = going;
    return {
      id: task.id,
      why:
        task.team?.role === "member"
          ? "helper"
          : going.waits
            ? "waiting"
            : going.works
              ? "working"
              : going.unanswered
                ? "unanswered"
                : null,
      // No team at all, too: with agent teams switched off a task that once led one says nothing of it, and the gateway
      // decides (WEB-U-888).
      teamEnded: !task.team || task.team.state === "ended",
      seen: () => {
        const { transcript, leftOut } = page();
        return { last_seq: transcript.lastSeq, left_out: leftOut };
      },
      box: () => {
        const { actions, attachments } = page();
        return {
          draft: actions.draft,
          setDraft: actions.setDraft,
          files: attachments,
        };
      },
      ask: (point) => layer.current?.ask(point),
      done: (landing) => layer.current?.done(landing),
    };
  }, [going, layer]);
}

/**
 * The question while one is asked, what is said once after a change, and where the focus goes then. In the page's body: the
 * transcript is no live region, and holds none.
 */
export function GoingBack({
  ref,
  going,
  goBack,
  transcript,
  leftOut,
}: {
  ref: Ref<Layer>;
  going: Going;
  goBack: GoBack;
  transcript: Transcript;
  leftOut: Parts;
}) {
  const { watchers, desktop } = going;
  // Bringing back whose answer was lost: the list says that it was made, and the box follows (WEB-U-904).
  useEffect(() => {
    heardBack(goBack.id, leftOut, goBack.box());
  }, [goBack, leftOut]);
  const [point, setPoint] = useState<Point | null>(null);
  const [landing, setLanding] = useState<Landing | null>(null);
  useImperativeHandle(ref, () => ({ ask: setPoint, done: setLanding }), []);
  const close = useCallback(() => setPoint(null), []);
  const landed = useRef<Landing | null>(null);
  useEffect(() => {
    if (!landing || landed.current === landing) return;
    const { focus } = landing;
    const place = document.querySelector<HTMLElement>(
      focus === "box" ? ".composer textarea" : `[data-turn="user-${focus}"]`,
    );
    // A turn that came back is there once the record says so; until then it stands in its opened fold, which goes.
    if (!place || place.closest(".left-out")) return;
    landed.current = landing;
    place.focus();
  }, [landing, leftOut]);
  return createPortal(
    <>
      {/* At the page's top: at the body's end, where it stands, it made the page a pixel taller than the window. */}
      <p className="sr-only going-back-said" aria-live="polite">
        {landing?.said}
      </p>
      {point && (
        <OpenedBoundary onClose={close} onRetry={() => setPoint(point)}>
          <Suspense fallback={null}>
            <GoBackDialog
              key={point.from}
              point={point}
              goBack={goBack}
              transcript={transcript}
              watchers={watchers}
              desktop={desktop}
              leftOut={leftOut}
              onClose={close}
            />
          </Suspense>
        </OpenedBoundary>
      )}
    </>,
    document.body,
  );
}
