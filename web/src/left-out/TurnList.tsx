import { createElement, Fragment, Suspense, type ReactNode } from "react";

import { useT } from "../i18n/I18nProvider";
import type { LeftOutPart } from "../protocol/generated/protocol";
import type { TurnView } from "../transcript/present";
import { PanelBoundary } from "../ui/PanelBoundary";
import { part as loaded } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";
import "../transcript/turns-catalogue";

import type { GoBack } from "./go-back";
import { partAt, seqOf, type Parts } from "./parts";

const LeftOutFold = loaded(() =>
  import("./LeftOutFold").then(({ LeftOutFold }) => LeftOutFold),
);

/** The part each turn lies in. A turn that begins at no event of its own goes with the one before it. */
export function partsOf(
  turns: readonly Pick<TurnView, "id">[],
  parts: Parts,
): (LeftOutPart | null)[] {
  let last: LeftOutPart | null = null;
  return turns.map(({ id }) => {
    const seq = seqOf(id);
    if (seq > 0) last = partAt(parts, seq);
    return last;
  });
}

/**
 * What has come since a part was left out, though it stands in the part's last turn: a watcher's end, a workspace that is
 * full, before the person's next message (WEB-U-910). Nobody left that out, and the fold is closed.
 */
export const isSince = (
  { id }: { id: string },
  part: LeftOutPart | null | undefined,
) => part != null && seqOf(id) > part.through;

/**
 * The transcript's own list: the drawn turns, those of a left-out part as one fold in their place, then what follows
 * them. A part never shows as one that is in, not while the fold's code is on its way, nor where it can't load.
 */
export function TurnList({
  turns,
  out,
  since,
  goBack,
  children: [drawn, ...rest],
}: {
  turns: readonly TurnView[];
  out: readonly (LeftOutPart | null)[];
  /** What of a left-out turn stands behind its fold ({@link isSince}). */
  since: (turn: TurnView, part: LeftOutPart) => ReactNode;
  goBack: GoBack | null;
  /** Each turn, drawn, then whatever stands after the last. */
  children: [ReactNode[], ...ReactNode[]];
}) {
  const t = useT();
  const list: ReactNode[] = [];
  for (let at = 0; at < turns.length;) {
    const part = out[at];
    if (!part) {
      list.push(drawn[at]);
      at += 1;
      continue;
    }
    let end = at;
    while (end < turns.length && out[end] === part) end += 1;
    const held = turns.slice(at, end);
    list.push(
      <PanelBoundary key={`left-out-${part.from}`}>
        <Suspense fallback={<Skeleton label={t("turn.loading")} />}>
          <LeftOutFold
            part={part}
            messages={held.filter(({ prompt }) => prompt).length}
            refused={held.some(({ failure }) => failure === "refused")}
            goBack={goBack}
          >
            {drawn.slice(at, end)}
          </LeftOutFold>
        </Suspense>
      </PanelBoundary>,
      <Fragment key={`since-${part.from}`}>
        {held.map((turn) => (
          <Fragment key={turn.id}>{since(turn, part)}</Fragment>
        ))}
      </Fragment>,
    );
    at = end;
  }
  // What follows the turns keeps its places as children, not as a list that would want keys.
  return createElement(
    "div",
    { className: "transcript-items", "data-testid": "transcript" },
    list,
    ...rest,
  );
}
