"use client";

import { useRef, type ReactNode } from "react";

import type { Translate } from "../i18n/translate";
import type { QueuedMessage } from "../protocol/generated/api";
import { Button } from "../ui/Button";
import { useOnGoneFocused } from "../ui/use-kept-focus";

import { shownText } from "./origin-text";
import "./turns-catalogue";

/** What a row takes of a wake's words: more than any row has room for; a wake can hold kilobytes. */
const FIRST_WORDS = 300;

/** The reports' words on one line, one report after the other, no more than a row can show. */
export function firstWords(
  reports: readonly QueuedMessage[],
  t: Translate,
): string {
  const words = {
    ended: t("prompt.watcherEnded"),
    stderr: t("prompt.watcherStderr"),
    limited: (limit: number) => t("prompt.watchersLimited", { limit }),
    older: (count: number) => t("prompt.watcherOlder", { count }),
  };
  return (
    reports
      .map(({ text, origin }) =>
        origin ? shownText(text, origin, words) : text,
      )
      .map((report) => report.replace(/\s+/g, " ").trim())
      .filter(Boolean)
      .join(" · ")
      .slice(0, FIRST_WORDS)
      // Never half of a sign that takes two places, such as an emoji.
      .replace(/[\uD800-\uDBFF]$/, "")
  );
}

/**
 * A waiting or dropped message's own action (Cancel, Send again, Dismiss): its row goes once it is done, so if it still
 * has the focus then, the composer hands the focus to the message box (WEB-U-586), as Stop and send now's does.
 */
export function RowAction({
  onClick,
  onGone,
  describedBy,
  children,
}: {
  onClick: () => void;
  onGone: () => void;
  describedBy?: string;
  children: ReactNode;
}) {
  const own = useRef<HTMLButtonElement>(null);
  useOnGoneFocused(own, onGone);
  return (
    <Button
      ref={own}
      variant="ghost"
      type="button"
      aria-describedby={describedBy}
      onClick={onClick}
    >
      {children}
    </Button>
  );
}
