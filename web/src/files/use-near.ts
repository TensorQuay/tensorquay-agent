import { useEffect, useRef, useState, type RefObject } from "react";

/**
 * Whether an element has come near the screen: a long task's pictures load as they are scrolled to. Once near it stays
 * so; a browser that can't tell is near at once.
 */
export function useNear<Element extends HTMLElement>(): [
  RefObject<Element | null>,
  boolean,
] {
  const [near, setNear] = useState(
    () => typeof IntersectionObserver === "undefined",
  );
  const waiting = useRef<Element>(null);
  useEffect(() => {
    const placeholder = waiting.current;
    if (near || !placeholder) return;
    const watch = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) setNear(true);
      },
      { rootMargin: "400px 0px" },
    );
    watch.observe(placeholder);
    return () => watch.disconnect();
  }, [near]);
  return [waiting, near];
}

/** As {@link useNear}, and whether the element is near the screen at this moment. It must stay the same element. */
export function useSight<Element extends HTMLElement>(): [
  RefObject<Element | null>,
  { near: boolean; inSight: boolean },
] {
  const [sight, setSight] = useState(() => {
    const untold = typeof IntersectionObserver === "undefined";
    return { near: untold, inSight: untold };
  });
  const watched = useRef<Element>(null);
  useEffect(() => {
    if (typeof IntersectionObserver === "undefined" || !watched.current) return;
    const watch = new IntersectionObserver(
      (entries) => {
        const inSight = entries.at(-1)?.isIntersecting ?? false;
        setSight((was) =>
          was.inSight === inSight
            ? was
            : { near: was.near || inSight, inSight },
        );
      },
      { rootMargin: "400px 0px" },
    );
    watch.observe(watched.current);
    return () => watch.disconnect();
  }, []);
  return [watched, sight];
}
