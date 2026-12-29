"use client";

import { Suspense } from "react";

import { useT } from "../i18n/I18nProvider";
import { part } from "../ui/part";
import { Skeleton } from "../ui/Skeleton";

const load = () => import("./AssistantMarkdown");
const Markdown = part(() =>
  load().then(({ AssistantMarkdown }) => AssistantMarkdown),
);

/**
 * Loads the parser before the first answer needs it: a page left open over an upgrade can't fetch it any more, and the
 * run that worked on ended with a failure in the conversation's place (WEB-U-744). A failed load is asked for again as the
 * answer is drawn.
 */
export function warmMarkdown() {
  load().catch(() => undefined);
}

/** Draws an answer's text once the parser is here; pending text stays in the transcript store. */
export function DeferredMarkdown({
  text,
  caret = false,
}: {
  text: string;
  /** The text is still arriving: the caret follows its last word (§8). */
  caret?: boolean;
}) {
  const t = useT();
  return (
    <Suspense
      fallback={<Skeleton label={t("markdown.formatting")} lines={1} />}
    >
      <Markdown text={text} caret={caret} />
    </Suspense>
  );
}
