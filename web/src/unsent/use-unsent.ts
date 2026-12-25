"use client";

import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { late, unsent, wakeUnsent, type OpenBox } from "./boxes";

/**
 * Registers a message box, so its text is kept when the page or the session ends, and comes back with it (boxes.ts).
 * Answers the line that asks for the files again, when some were attached then.
 */
export function useUnsent(
  now: Omit<
    OpenBox,
    "showLost" | "changed" | "begun" | "left" | "early" | "waits"
  >,
): ReactNode {
  const [lost, showLost] = useState<ReactNode>(null);
  const box = useRef<OpenBox>({ ...now, showLost });
  // Attached again, or sent without them: the line has done its work.
  if (lost && (now.files || now.sending !== null)) showLost(null);
  const begun = now.text !== "" || now.files;
  useLayoutEffect(() => {
    // Sent or emptied: what comes next is begun on a page that shows what it holds.
    if (box.current.text && !now.text) box.current.early = undefined;
    Object.assign(box.current, now, begun && { begun }).changed?.();
  });
  useLayoutEffect(() => {
    if (unsent.early !== undefined) box.current.early = unsent.early;
    unsent.early = undefined;
  }, []);
  const { name, account } = now;
  useLayoutEffect(() => {
    const open = box.current;
    unsent.boxes.add(open);
    return () => {
      unsent.boxes.delete(open);
      open.changed = undefined;
      if (!open.begun) return;
      const gone = { ...open };
      open.begun = false;
      // A box that opens before this is kept asks for it too.
      unsent.returned = true;
      void late().then(
        ({ keepBox }) => keepBox(gone),
        () => undefined,
      );
    };
  }, [name, account]);
  useEffect(() => {
    if (account) unsent.account = account;
    if (account) wakeUnsent(box.current);
  }, [name, account]);
  useEffect(() => {
    if (begun) late().catch(() => undefined);
  }, [begun]);
  // Nobody looks, and a phone may end the tab without another word: what changes now is kept at once, such as a
  // message that was refused and is back in its box.
  const { text, sending, making } = now;
  useEffect(() => {
    const open = box.current;
    if ((open.begun || making) && document.visibilityState !== "visible")
      void late().then(
        ({ keepOpen }) => keepOpen(open),
        () => undefined,
      );
  }, [text, sending, making]);
  return lost;
}
