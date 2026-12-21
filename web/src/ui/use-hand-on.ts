import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";

import { useCoarsePointer } from "./use-coarse-pointer";
import { useOnGoneFocused } from "./use-kept-focus";

/** Whether focusing `node` would open a touch screen's keyboard. */
export function opensKeyboard(node: HTMLElement) {
  if (node instanceof HTMLTextAreaElement || node.isContentEditable)
    return true;
  return (
    node instanceof HTMLInputElement &&
    !["button", "checkbox", "radio", "reset", "submit"].includes(node.type)
  );
}

/** Stops Enter's repeats before anything in the page hears them, until Enter is pressed anew. */
function stopRepeat(event: KeyboardEvent) {
  if (event.key !== "Enter") return;
  if (event.repeat) {
    event.preventDefault();
    event.stopImmediatePropagation();
  } else window.removeEventListener("keydown", stopRepeat, true);
}

/**
 * Enter held down presses `own` once: its repeats would go on to press whatever takes the focus next, such as the next
 * person's Remove, or send the message box's text (WEB-U-596 to WEB-U-601). They are stopped across the page until Enter
 * is pressed anew, as `own` may be gone by then.
 */
export function useOnePressPerKey(own: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const node = own.current;
    const pressed = (event: KeyboardEvent) => {
      if (event.key !== "Enter") return;
      if (event.repeat) {
        event.preventDefault();
        return;
      }
      window.addEventListener("keydown", stopRepeat, true);
    };
    node?.addEventListener("keydown", pressed);
    return () => node?.removeEventListener("keydown", pressed);
  }, [own]);
}

/**
 * Two controls that take turns, such as Add and Remove (WEB-U-598, WEB-U-599): the one that goes with the focus on it
 * calls what this returns (useOnGoneFocused), and once the update is in the page `other`'s control takes the focus. A
 * text box doesn't on a touch screen.
 */
export function useSwappedFocus(other: () => HTMLElement | null | undefined) {
  const coarse = useCoarsePointer();
  const handed = useRef(false);
  useLayoutEffect(() => {
    if (!handed.current) return;
    handed.current = false;
    const node = other();
    if (node && !(coarse && opensKeyboard(node))) node.focus();
  });
  return () => {
    handed.current = true;
  };
}

/**
 * A control that goes with its own row, such as a chip's × (WEB-U-588, WEB-U-589, WEB-U-592, WEB-U-594): if it still
 * has the focus then, the next enabled control matching `controls` within `list` takes it, else the previous one, else
 * `fallback`. The fallback returns what takes the focus, which is skipped on a touch screen if it is a text box; or it
 * moves the focus itself and returns nothing (the composer's handover, which keeps its own touch rule). `active`, read
 * when the control goes, limits it to the ways of going that are the person's (by default, every one).
 */
export function useHandOn(
  own: RefObject<HTMLElement | null>,
  {
    list,
    controls = "button",
    fallback,
    active,
  }: {
    list: string;
    controls?: string;
    fallback?: (node: Element) => HTMLElement | null | undefined | void;
    active?: () => boolean;
  },
) {
  const coarse = useCoarsePointer();
  // Called while the going control still has the focus and is still in the page (useOnGoneFocused).
  const gone = () => {
    const node = own.current ?? document.activeElement;
    if (!node || (active && !active())) return;
    const all = [
      ...(node.closest(list)?.querySelectorAll<HTMLElement>(controls) ?? []),
    ].filter(
      (control) => control === node || !(control as HTMLButtonElement).disabled,
    );
    const at = all.indexOf(node as HTMLElement);
    const next = at < 0 ? undefined : (all[at + 1] ?? all[at - 1]);
    if (next) {
      next.focus();
      return;
    }
    const box = fallback?.(node);
    if (box && !(coarse && opensKeyboard(box))) box.focus();
  };
  useOnGoneFocused(own, gone);
  useOnePressPerKey(own);
}
