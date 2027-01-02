"use client";

import { TriangleAlert, X } from "lucide-react";
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
  type FocusEvent,
} from "react";

import { fewConnections } from "../api/in-sight";
import { useOutOfReach, useSlowReach } from "../api/use-reach";
import { useT } from "../i18n/I18nProvider";
import { APP_NAME } from "../lib/app";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";
import { useCoarsePointer } from "../ui/use-coarse-pointer";
import { opensKeyboard } from "../ui/use-hand-on";

/** How many task headers have a band's place under them, and whether the person closed the band for this loss. */
let headers = 0;
let closed = false;
const listeners = new Set<() => void>();
const tell = () => {
  for (const listener of listeners) listener();
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

/**
 * The lasting notice that no request of the page gets through (WEB-U-750): a band that covers nothing, under a task's
 * header, or at the top of the main area on a page without one. Closed, it stays away on every page until the server
 * answers. While it shows, the buttons it stands for (`reload-own`) are hidden by the stylesheet, but for a dialog's.
 */
export function LostBand({ under }: { under: "header" | "page" }) {
  const away = useOutOfReach();
  const out = useSlowReach() ? "slow" : away;
  const isClosed = useSyncExternalStore(
    subscribe,
    () => closed,
    () => false,
  );
  const underHeader = useSyncExternalStore(
    subscribe,
    () => headers > 0,
    () => false,
  );
  useLayoutEffect(() => {
    if (under === "page") return;
    headers += 1;
    tell();
    return () => {
      headers -= 1;
      tell();
    };
  }, [under]);
  const over = out === null;
  useEffect(() => {
    if (!over || !closed) return;
    closed = false;
    tell();
  }, [over]);
  if (!out || isClosed || underHeader !== (under === "header")) return null;
  return <Band out={out} />;
}

function Band({ out }: { out: "lost" | "cutOff" | "slow" }) {
  const t = useT();
  const own = useRef<HTMLDivElement>(null);
  // The control focused before the band, for this visit only, as the notifications keep it (WEB-U-600).
  const before = useRef<HTMLElement | null>(null);
  const coarse = useCoarsePointer();
  useLayoutEffect(() => {
    const band = own.current;
    if (!band) return;
    keepPlace(band, true);
    // The keyboard was on a button that this band stands for, and that goes now: it stays on the same words.
    const from = document.activeElement;
    const taken =
      from instanceof HTMLElement &&
      from.matches(".reload-own") &&
      !from.closest("dialog")
        ? from
        : null;
    if (taken) band.querySelector<HTMLElement>("button")?.focus();
    return () => {
      const back = band.contains(document.activeElement) ? taken : null;
      keepPlace(band, false);
      // Shown again only once the band is gone.
      if (back) queueMicrotask(() => back.focus());
    };
  }, []);
  // On a phone the files panel lies over the task from the header's end: from the band's end while there is one.
  useLayoutEffect(() => {
    const band = own.current;
    const layout = band?.closest<HTMLElement>(".conversation-layout");
    if (!band || !layout || typeof ResizeObserver === "undefined") return;
    const place = () =>
      layout.style.setProperty(
        "--band-end",
        `${Math.round(band.getBoundingClientRect().bottom - layout.getBoundingClientRect().top)}px`,
      );
    const observer = new ResizeObserver(place);
    observer.observe(band);
    place();
    return () => {
      observer.disconnect();
      layout.style.removeProperty("--band-end");
    };
  }, []);
  const few = fewConnections();
  const message =
    out === "cutOff"
      ? t("error.pageCutOff")
      : out === "slow"
        ? few
          ? t("error.manyWindows", { product: APP_NAME })
          : t("error.serverSlow")
        : few
          ? t("error.lostOrMany", { product: APP_NAME })
          : t("error.serverLost");
  return (
    <div
      ref={own}
      className="lost-band"
      role="alert"
      onFocus={(event: FocusEvent) => {
        const from = event.relatedTarget;
        if (from instanceof HTMLElement && !own.current?.contains(from))
          before.current = from;
      }}
    >
      <Icon glyph={TriangleAlert} size={16} />
      <span className="lost-band-message type-small">{message}</span>
      <span className="lost-band-actions">
        {out !== "slow" && (
          <Button variant="ghost" onClick={() => window.location.reload()}>
            {t("error.reloadPage")}
          </Button>
        )}
        <Button
          variant="ghost"
          className="icon-button"
          aria-label={t("toast.dismiss", { message })}
          onClick={() => {
            const to = before.current;
            if (
              to &&
              !to.matches(".reload-own") &&
              !(coarse && opensKeyboard(to))
            )
              to.focus();
            closed = true;
            tell();
          }}
        >
          <Icon glyph={X} size={16} />
        </Button>
      </span>
    </div>
  );
}

/**
 * The band takes its height from the transcript's top, and gives it back: the transcript scrolls by as much, so that no
 * line moves under a reader's eyes, and one who follows the end stays there.
 */
function keepPlace(band: HTMLElement, comes: boolean) {
  const scroller = band.parentElement?.querySelector(
    ":scope > .transcript-scroll",
  );
  if (!scroller) return;
  const { scrollTop } = scroller;
  const top = () => scroller.getBoundingClientRect().top;
  band.hidden = false;
  const withBand = top();
  band.hidden = true;
  const without = top();
  band.hidden = !comes;
  scroller.scrollTop = scrollTop + (comes ? 1 : -1) * (withBand - without);
}
