import { hashKey, type QueryKey } from "@tanstack/react-query";
import { useLayoutEffect, useRef } from "react";

import { pressFor } from "./page-asks";

/**
 * A view of the files that a person opened, or went to: the first read of each of its queries is theirs. Not `opened`: it
 * came with the page, as the panel does that was left open. Called before the view's query, so the read finds the press.
 */
export function useOpened(key: QueryKey, opened = true) {
  const hash = hashKey(key);
  const last = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (last.current === hash) return;
    if (opened) pressFor(key);
    last.current = hash;
  });
}
