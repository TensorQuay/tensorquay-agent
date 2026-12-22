import { act, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Event } from "../protocol/generated/protocol";
import { frame } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";
import { fullMoment, shortMoment } from "./turn-time";

const NOW = "2026-12-18T12:00:00+08:00";
/** The whole moment in British English; the comma after the weekday differs between versions of the locale data. */
const WHOLE = /^Friday,? 18 December 2026 at 10:42 GMT\+8$/;
/** One event at `ts`, in run `run`. */
type At = readonly [ts: string, event: Event, run?: string | undefined];

function transcriptOf(frames: readonly At[]) {
  return frames
    .map(([ts, event, run = "r-1"], index) => ({
      ...frame(index + 1, event),
      run_id: run,
      ts,
    }))
    .reduce(apply, emptyTranscript());
}
function show(frames: readonly At[]) {
  return render(<TranscriptView transcript={transcriptOf(frames)} />);
}
const asked = (text: string): Event => ({
  type: "message.user",
  text,
  attachments: [],
});
const started = (run = "r-1"): Event => ({ type: "run.started", run_id: run });
const answered: Event = { type: "text.delta", text: "Done." };
const completed = (run = "r-1"): Event => ({
  type: "run.completed",
  run_id: run,
});
/** The times on the page, as they read. */
const times = () =>
  [...document.querySelectorAll('time > [aria-hidden="true"]')].map(
    (time) => time.textContent,
  );

beforeEach(() => {
  vi.stubEnv("TZ", "Asia/Singapore");
  vi.useFakeTimers({
    now: new Date(NOW),
    toFake: ["Date", "setTimeout", "clearTimeout"],
  });
  vi.spyOn(navigator, "languages", "get").mockReturnValue(["en-GB", "en"]);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

// TEST: WEB-U-651
describe("WEB-U-651 each message shows when the agent got it", () => {
  it("under its words, live and on replay alike", () => {
    show([["2026-12-18T10:42:10+08:00", asked("Add the returns.")]]);
    const message = screen.getByRole("article", { name: "Your message" });
    expect(message).toHaveTextContent("Add the returns.");
    // Under the bubble, not in it.
    expect(within(message).queryByText("10:42")).not.toBeInTheDocument();
    expect(times()).toEqual(["10:42"]);
    expect(
      message.compareDocumentPosition(screen.getByText("10:42")) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });
  it("shows none for a message that isn't in the journal yet", () => {
    render(<TranscriptView transcript={emptyTranscript()} />);
    expect(times()).toEqual([]);
  });
  it.each([
    [
      "a watcher's",
      {
        ...asked("line"),
        origin: { kind: "watcher", watcher: "w1" },
      } as Event,
    ],
    [
      "a team's wake",
      { ...asked("wake"), team_wake: true } as unknown as Event,
    ],
    [
      "a channel's wake",
      { ...asked("wake"), channel_wake: true } as unknown as Event,
    ],
  ])("shows %s time the same way", (_, event) => {
    show([["2026-12-18T09:05:00+08:00", event]]);
    expect(times()).toEqual(["09:05"]);
  });
});

// TEST: WEB-U-652
describe("WEB-U-652 each answer shows when and how its run ended", () => {
  const run = (end: Event, at = "2026-12-18T10:47:00+08:00"): At[] => [
    ["2026-12-18T10:42:00+08:00", asked("Do it")],
    ["2026-12-18T10:42:01+08:00", started()],
    ["2026-12-18T10:46:59+08:00", answered],
    [at, end],
  ];
  it.each<[string, Event]>([
    ["Answered", completed()],
    ["Stopped", { type: "run.cancelled", run_id: "r-1" }],
    [
      "Failed",
      {
        type: "run.failed",
        run_id: "r-1",
        code: "provider_error",
        reason: "The model stopped.",
      },
    ],
  ])("%s", (word, end) => {
    show(run(end));
    const footer = document.querySelector<HTMLElement>(".turn-footer");
    expect(footer?.querySelector(".turn-ended")).toHaveTextContent(
      new RegExp(`^${word} 10:47`),
    );
    // It leads the summary, whose dot is drawn, never read or copied.
    expect(footer?.firstElementChild).toHaveClass("turn-ended");
    expect(footer).not.toHaveTextContent("·  ·");
  });
  it("says a plain stop once, with its time", () => {
    show(run({ type: "run.cancelled", run_id: "r-1" }));
    expect(screen.getAllByText(/^Stopped/)).toHaveLength(1);
    // With no time to say, the words stay.
    show(run({ type: "run.cancelled", run_id: "r-1" }, "soon"));
    expect(screen.getByText("Stopped.")).toBeInTheDocument();
  });
  it("shows no end while the run goes", () => {
    show(run(completed()).slice(0, 3));
    expect(document.querySelector(".turn-ended")).toBeNull();
    expect(times()).toEqual(["10:42"]);
  });
  it("gives each turn its own times", () => {
    show([
      ["2026-12-17T22:10:00+08:00", asked("First")],
      ["2026-12-17T22:10:01+08:00", started()],
      ["2026-12-17T22:14:00+08:00", completed()],
      ["2026-12-18T10:42:00+08:00", asked("Second"), "r-2"],
      ["2026-12-18T10:42:01+08:00", started("r-2"), "r-2"],
      ["2026-12-18T10:47:00+08:00", completed("r-2"), "r-2"],
    ]);
    expect(times()).toEqual([
      "17 Dec, 22:10",
      "17 Dec, 22:14",
      "10:42",
      "10:47",
    ]);
  });
});

// TEST: WEB-U-653
describe("WEB-U-653 times read as the reader's own", () => {
  const now = new Date(NOW);
  it("says the day only when it isn't today, and the year when it isn't this one", () => {
    expect(shortMoment("2026-12-18T00:01:00+08:00", "en-GB", now)).toBe(
      "00:01",
    );
    // The same UTC day, yesterday for the reader.
    expect(shortMoment("2026-12-17T23:59:00+08:00", "en-GB", now)).toBe(
      "17 Dec, 23:59",
    );
    expect(shortMoment("2025-12-17T22:10:00+08:00", "en-GB", now)).toBe(
      "17 Dec 2025, 22:10",
    );
  });
  it.each([
    ["en-US", /^10:42\sAM$/, /^Dec 17, 10:10\sPM$/],
    ["ja", /^10:42$/, /^12月17日 22:10$/],
    ["fr", /^10:42$/, /^17 déc\.,? (à )?22:10$/],
    ["ko", /^오전 10:42$/, /^12월 17일 오후 10:10$/],
  ])("in %s's own order and clock", (locale, today, earlier) => {
    expect(shortMoment("2026-12-18T10:42:00+08:00", locale, now)).toMatch(
      today,
    );
    expect(shortMoment("2026-12-17T22:10:00+08:00", locale, now)).toMatch(
      earlier,
    );
  });
  it("gives the full moment as its tooltip and its name", () => {
    expect(fullMoment("2026-12-18T10:42:00+08:00", "en-GB")).toMatch(WHOLE);
    show([["2026-12-18T10:42:00+08:00", asked("Hello")]]);
    const time = document.querySelector<HTMLElement>("time");
    // What a screen reader reads: the whole moment, never the short one beside it.
    expect(time?.querySelector(".sr-only")).toHaveTextContent(WHOLE);
    expect(time).toHaveAttribute("datetime", "2026-12-18T10:42:00+08:00");
    // Reached by the keyboard too, and drawn by the page's own hint.
    time?.focus();
    expect(time).toHaveFocus();
    expect(
      time?.closest(".hint-anchor")?.querySelector(".hint"),
    ).toHaveTextContent(WHOLE);
  });
  it("adds the day by itself once midnight has passed", () => {
    show([["2026-12-18T10:42:00+08:00", asked("Hello")]]);
    expect(times()).toEqual(["10:42"]);
    act(() => {
      vi.advanceTimersByTime(12 * 3_600_000 + 1000);
    });
    expect(times()).toEqual(["18 Dec, 10:42"]);
  });
  it("follows the browser's region in the page's language, and only there", () => {
    const languages = vi.spyOn(navigator, "languages", "get");
    const at = "2026-12-17T22:10:00+08:00";
    for (const [tags, says] of [
      [["en-US"], /^Dec 17, 10:10\sPM$/],
      [["fr-FR", "en-SG"], /^17 Dec, 10:10\spm$/],
      [["fr-FR"], /^Dec 17, 10:10\sPM$/],
    ] as const) {
      languages.mockReturnValue(tags);
      const { unmount } = show([[at, asked("Hello")]]);
      expect(times()[0]).toMatch(says);
      unmount();
    }
  });
});

// TEST: WEB-U-654
describe("WEB-U-654 a time ahead of the reader's clock or unreadable breaks nothing", () => {
  it("shows a time a few minutes ahead as it is", () => {
    show([["2026-12-18T12:04:00+08:00", asked("Hello")]]);
    expect(times()).toEqual(["12:04"]);
  });
  it.each(["", "soon", "2026-13-45T99:00:00Z"])(
    "shows no time for %j",
    (ts) => {
      show([
        [ts, asked("Hello")],
        ["2026-12-18T10:42:01+08:00", started()],
        [ts, completed()],
      ]);
      expect(screen.getByText("Hello")).toBeInTheDocument();
      expect(times()).toEqual([]);
      expect(document.querySelector(".turn-ended")).toBeNull();
    },
  );
});
