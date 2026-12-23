import { useEffect, useRef } from "react";

/** How long until a part that failed is asked for again. */
const AFTER_MS = 10_000;

/**
 * In the place of a part that draws nothing itself and failed: nothing is said, as there is nothing missing to see and
 * nothing a person could press for, and it is asked for again by itself (WEB-U-749). A `PanelBoundary`'s `fallback`.
 */
export function AskAgain({ retry }: { retry: () => void }) {
  const latest = useRef(retry);
  useEffect(() => {
    latest.current = retry;
  });
  useEffect(() => {
    const later = setTimeout(() => latest.current(), AFTER_MS);
    return () => clearTimeout(later);
  }, []);
  return null;
}
