import { useEffect, useLayoutEffect, useRef } from "react";

import type { QueuedMessage } from "../protocol/generated/api";

type Waiting = Pick<QueuedMessage, "id"> & { author: { id: string } };

/**
 * Keeps what joins the waiting list in view (WEB-U-613): the list shows about two messages on a phone, and one the person
 * has just sent, out of sight below, looks lost and is sent again. It goes to the last waiting message when that is the
 * person's own, or when the list already stood at its end; never when the page opens, nor while they read further up and
 * another person's comes. Only the list scrolls, or on a short screen the place around it that holds the heading too
 * (WEB-E2E-177): the transcript stays where it is.
 */
export function useNewestInView(held: readonly Waiting[], me: string | null) {
  const list = useRef<HTMLUListElement>(null);
  const before = useRef<{ ids: readonly string[]; shown: boolean }>({
    ids: [],
    shown: false,
  });
  const atEnd = useRef(true);
  const ids = held.map((message) => message.id);
  const key = ids.join();
  useLayoutEffect(() => {
    const ul = list.current;
    const { ids: known, shown } = before.current;
    before.current = { ids, shown: ul !== null };
    if (!ul) return;
    const box = scrollerOf(ul);
    const last = held.at(-1);
    if (
      shown &&
      last &&
      ids.some((id) => !known.includes(id)) &&
      (atEnd.current || last.author.id === me)
    ) {
      const view = box.getBoundingClientRect();
      const item = ul.children[held.length - 1]!.getBoundingClientRect();
      // Its beginning, when the list can't show all of it.
      const past = Math.min(item.bottom - view.bottom, item.top - view.top);
      if (past > 0) box.scrollTop += past;
    }
    atEnd.current = endOf(box);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only a changed list moves it, not each keystroke
  }, [key]);
  const shown = held.length > 0;
  useEffect(() => {
    const ul = list.current;
    if (!ul) return;
    // Either may be the one that scrolls, as the screen's height changes.
    const places = [ul, ul.parentElement].filter((place) => place !== null);
    const scrolled = () => {
      atEnd.current = endOf(scrollerOf(ul));
    };
    for (const place of places)
      place.addEventListener("scroll", scrolled, { passive: true });
    return () => {
      for (const place of places) place.removeEventListener("scroll", scrolled);
    };
  }, [shown]);
  return list;
}

const endOf = (box: Element) =>
  box.scrollHeight - box.scrollTop - box.clientHeight < 2;

/** The list, or the place around it when that is what scrolls and the list doesn't (a short screen). */
function scrollerOf(list: HTMLElement): HTMLElement {
  const around = list.parentElement;
  const scrolls = (element: Element) =>
    /auto|scroll/.test(getComputedStyle(element).overflowY);
  return around && !scrolls(list) && scrolls(around) ? around : list;
}
