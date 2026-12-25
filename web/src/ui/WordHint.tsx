"use client";

import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";

import { useTip } from "./use-tip";

/**
 * Short words that carry their whole sentence as a hint, where the place has room for the words alone (a table's note).
 * For everyone, unlike a title: on hover, on keyboard focus and on a press (touch), and read out as the words'
 * description. Esc, a press elsewhere or the focus leaving closes it.
 */
export function WordHint({ words, hint }: { words: string; hint: string }) {
  const [hover, setHover] = useState(false);
  const [focus, setFocus] = useState(false);
  const [pressed, setPressed] = useState(false);
  const holder = useRef<HTMLSpanElement>(null);
  const id = useId();
  const shown = hover || focus || pressed;
  const { host, bubble } = useTip(holder, shown, hint, () => setHover(false));
  useEffect(() => {
    if (!shown) return;
    const close = () => {
      setHover(false);
      setFocus(false);
      setPressed(false);
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    const outside = (event: PointerEvent) => {
      if (
        !(event.target instanceof Node) ||
        !holder.current?.contains(event.target)
      )
        close();
    };
    addEventListener("keydown", key);
    addEventListener("pointerdown", outside);
    return () => {
      removeEventListener("keydown", key);
      removeEventListener("pointerdown", outside);
    };
  }, [shown]);
  return (
    <span
      ref={holder}
      className="word-hint"
      onPointerEnter={(event) => setHover(event.pointerType !== "touch")}
      onPointerLeave={() => setHover(false)}
      onFocus={(event) => setFocus(event.target.matches(":focus-visible"))}
      onBlur={() => {
        setFocus(false);
        setPressed(false);
      }}
    >
      <button
        type="button"
        aria-describedby={id}
        onClick={() => setPressed((was) => !was)}
      >
        {words}
      </button>
      <span id={id} hidden>
        {hint}
      </span>
      {shown &&
        host &&
        createPortal(
          <span
            ref={bubble}
            className="action-tooltip type-small"
            aria-hidden="true"
          >
            {hint}
          </span>,
          host,
        )}
    </span>
  );
}
