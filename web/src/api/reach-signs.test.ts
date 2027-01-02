import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { answered, live, type Reach, reachNow, unanswered } from "./reach";

/** The server's sign of life on an open stream comes this often. */
const SIGN_MS = 15_000;
const stream = Object.assign(new EventTarget(), { readyState: 1 });

beforeEach(() => {
  vi.useFakeTimers();
  stream.readyState = 1;
  live(stream);
});
afterEach(() => {
  answered();
  stream.readyState = 2;
  vi.useRealTimers();
});

/**
 * What the page says, second by second, while no request is answered: one fails every `every` seconds from the start, and
 * the stream's first sign of life comes after `offset` seconds.
 */
function said(
  offset: number,
  every: number,
  { silent, until = Infinity }: { silent: boolean; until?: number },
): Reach[] {
  stream.dispatchEvent(new Event("alive"));
  vi.advanceTimersByTime(SIGN_MS - offset * 1_000);
  const all: Reach[] = [];
  for (let second = 0; second < 90; second += 1) {
    if (second % 15 === offset && second < until)
      stream.dispatchEvent(new Event("alive"));
    if (second % every === 0) unanswered(silent);
    all.push(reachNow());
    vi.advanceTimersByTime(1_000);
  }
  return all;
}

// Found on 1 Jan 2027 by playing the rule on a made clock: when no sign fell between two requests, the page offered the
// reload for up to 13 s in the middle of a healthy, quiet run.
describe("WEB-U-968 the server's next sign of life is waited for", () => {
  const offsets = Array.from({ length: 15 }, (_, second) => second);

  it.each(offsets)(
    "a quiet run is never called lost, first sign after %i s",
    (offset) => {
      const all = said(offset, 10, { silent: true });
      expect(all).not.toContain("lost");
      expect(all.at(-1)).toBe("slow");
    },
  );

  it.each(offsets)(
    "a page that was cut off says so at once in the right words, first sign after %i s",
    (offset) => {
      const all = said(offset, 3, { silent: false });
      expect(all).not.toContain("lost");
      expect(all.at(-1)).toBe("cutOff");
      expect(all.indexOf("cutOff")).toBeLessThanOrEqual(18);
    },
  );

  it("doesn't wait for a sign by a clock that was set back", () => {
    stream.dispatchEvent(new Event("alive"));
    vi.setSystemTime(Date.now() - 3_600_000);
    for (let second = 0; second < 12; second += 3) {
      unanswered();
      vi.advanceTimersByTime(3_000);
    }
    expect(reachNow()).toBe("lost");
  });

  it.each(offsets)(
    "a server that is gone behind an open stream is called lost, last sign after %i s",
    (offset) => {
      const all = said(offset, 3, { silent: false, until: 0 });
      expect(all).not.toContain("cutOff");
      expect(all).not.toContain("slow");
      // 20 s after its last sign at the latest, and never before the 8 s of any other loss.
      expect(all.indexOf("lost")).toBeGreaterThanOrEqual(8);
      expect(all.indexOf("lost")).toBeLessThanOrEqual(24);
    },
  );
});
