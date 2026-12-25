"use client";

import {
  useEffect,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
  type RefObject,
} from "react";

/**
 * Places a tip beside the control it belongs to, and returns where it renders and its ref. Shared by the icon buttons (IconAction)
 * and the words that carry a hint (WordHint), so both sit and move alike. `onGone`: the pointer has left the control.
 */
export function useTip(
  holder: RefObject<HTMLElement | null>,
  shown: boolean,
  tip: string,
  onGone: () => void,
): { host: HTMLElement | null; bubble: RefObject<HTMLSpanElement | null> } {
  const bubble = useRef<HTMLSpanElement>(null);
  const gone = useRef(onGone);
  useEffect(() => {
    gone.current = onGone;
  });
  // Where the tip renders: the button's dialog, else the page; read again once the button has mounted.
  const host = useSyncExternalStore(
    noSubscription,
    () => holder.current?.closest("dialog") ?? document.body,
    () => null,
  );
  useLayoutEffect(() => {
    const own = holder.current;
    const tooltip = bubble.current;
    if (!shown || !own || !tooltip) return;
    // In the window's coordinates, as the button is now.
    const place = () => {
      const button = own.getBoundingClientRect();
      const width = tooltip.offsetWidth;
      const height = tooltip.offsetHeight;
      // The token gap; an environment without the stylesheet (tests) places it flush.
      const gap =
        parseFloat(getComputedStyle(tooltip).getPropertyValue("--space-1")) ||
        0;
      const panel = own.closest("[data-tip-bounds]")?.getBoundingClientRect();
      const low = Math.max(gap, panel ? panel.left + gap : gap);
      const high = Math.min(
        innerWidth - gap,
        panel ? panel.right - gap : innerWidth - gap,
      );
      const centred = button.left + button.width / 2 - width / 2;
      tooltip.style.left = `${Math.max(low, Math.min(centred, high - width))}px`;
      const above = button.top - height - gap >= 0;
      tooltip.style.top = `${above ? button.top - height - gap : button.bottom + gap}px`;
    };
    place();
    // A browser may send no leave: after a Send clicked with the pointer left on it through Sending, the run and Send
    // again, none came (WEB-U-429). A pointer move anywhere outside the button ends the tip the pointer brought.
    const moved = (event: PointerEvent) => {
      if (!(event.target instanceof Node) || !own.contains(event.target))
        gone.current();
    };
    addEventListener("scroll", place, true);
    addEventListener("resize", place);
    addEventListener("pointermove", moved);
    return () => {
      removeEventListener("scroll", place, true);
      removeEventListener("resize", place);
      removeEventListener("pointermove", moved);
    };
  }, [shown, tip, holder]);
  return { host, bubble };
}

function noSubscription() {
  return () => {};
}
