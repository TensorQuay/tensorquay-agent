import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject,
} from "react";

/**
 * Whether a control has the keyboard's focus, for a control that stays focusable and `aria-disabled` while it is
 * unavailable instead of a native disabled that would drop the focus to the page (WEB-U-273; the owner's rule, keep the
 * focus unless the person moves away). The window losing the focus (the file chooser, another window) isn't the person
 * moving away, so it keeps the control's focused form.
 */
export function useKeptFocus(): {
  focused: boolean;
  onFocusChange: (now: boolean) => void;
} {
  const [focused, setFocused] = useState(false);
  const onFocusChange = useCallback((now: boolean) => {
    if (now || document.hasFocus()) setFocused(now);
  }, []);
  return { focused, onFocusChange };
}

/**
 * A kept-focus control that goes while it has the focus (the chips cleared once the message is sent, Send now once the
 * run stops) says so (`onGone`), so the composer can hand the focus to the message box: the person didn't move away.
 * A layout effect's cleanup runs before React removes the control's node, while it still has the focus.
 */
export function useOnGoneFocused(
  control: RefObject<HTMLElement | null>,
  onGone: (() => void) | undefined,
) {
  const latest = useRef(onGone);
  useLayoutEffect(() => {
    latest.current = onGone;
  });
  useLayoutEffect(() => {
    const node = control.current;
    return () => {
      if (node && document.activeElement === node) latest.current?.();
    };
  }, [control]);
}
