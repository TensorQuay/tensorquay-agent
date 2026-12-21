"use client";

import { Check, Info, TriangleAlert, X } from "lucide-react";
import { useRef, useSyncExternalStore, type RefObject } from "react";

import { useT } from "../i18n/I18nProvider";

import { Button } from "./Button";
import { Icon } from "./Icon";
import { toastStore, type ToastStore } from "./toast-store";
import { useCoarsePointer } from "./use-coarse-pointer";
import { opensKeyboard, useOnePressPerKey } from "./use-hand-on";

/** Announces store messages with accessible dismissal and optional actions. */
export function Toast({
  store = toastStore,
  preview = false,
}: {
  store?: ToastStore;
  preview?: boolean;
}) {
  const t = useT();
  const entries = useSyncExternalStore(
    store.subscribe,
    store.snapshot,
    store.serverSnapshot,
  );
  // The control focused before the messages, for this visit only (WEB-U-600).
  const before = useRef<HTMLElement | null>(null);
  return (
    <section
      onFocus={(event) => {
        const from = event.relatedTarget;
        if (from instanceof HTMLElement && !event.currentTarget.contains(from))
          before.current = from;
      }}
      onBlur={(event) => {
        // The window losing the focus isn't the person leaving the messages.
        if (
          document.hasFocus() &&
          !event.currentTarget.contains(event.relatedTarget)
        )
          before.current = null;
      }}
      aria-label={t("toast.region")}
      className={`toast-region ${preview ? "toast-preview" : ""}`}
    >
      {entries.map((entry) => (
        <div
          className="toast"
          role={entry.tone === "error" ? "alert" : "status"}
          key={entry.id}
        >
          <Icon
            glyph={
              entry.tone === "error"
                ? TriangleAlert
                : entry.tone === "success"
                  ? Check
                  : Info
            }
            size={16}
          />
          <span className="toast-message">{entry.message}</span>
          {entry.link}
          {entry.action && (
            <Button variant="ghost" onClick={entry.action.onClick}>
              {entry.action.label}
            </Button>
          )}
          <Dismiss
            label={t("toast.dismiss", { message: entry.message })}
            before={before}
            onClick={() => store.dismiss(entry.id)}
          />
        </div>
      ))}
    </section>
  );
}

/**
 * A message's Dismiss (WEB-U-600): pressed with the focus on it, it gives the focus to the next message's Dismiss, else to
 * the control focused before the messages, never a text box on a touch screen, else to nothing. It does so before the
 * message goes, while the control can still hear it; a message that goes by itself moves nothing.
 */
function Dismiss({
  label,
  before,
  onClick,
}: {
  label: string;
  before: RefObject<HTMLElement | null>;
  onClick: () => void;
}) {
  const own = useRef<HTMLButtonElement>(null);
  const coarse = useCoarsePointer();
  function handOn(node: HTMLElement) {
    if (document.activeElement !== node) return;
    const next = node
      .closest(".toast")
      ?.nextElementSibling?.querySelector<HTMLElement>(".toast-dismiss");
    const to = next ?? before.current;
    if (to && !(coarse && opensKeyboard(to))) to.focus();
  }
  useOnePressPerKey(own);
  return (
    <Button
      ref={own}
      variant="ghost"
      className="icon-button toast-dismiss"
      aria-label={label}
      onClick={(event) => {
        handOn(event.currentTarget);
        onClick();
      }}
    >
      <Icon glyph={X} size={16} />
    </Button>
  );
}
