import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { english } from "../i18n/translate";
import { apply, emptyTranscript } from "../transcript/reducer";
import type { ScreenNoticeView } from "../transcript/types";

import {
  screenNoticeWords,
  signInMayRemain,
  takenOver,
  useScreenLines,
  waitsAfterHandBack,
} from "./notices";
import { screenState } from "./screen-state";
import { statusKey } from "./ScreenPanel";

afterEach(() => {
  vi.restoreAllMocks();
});

const by = { id: "p-1", name: "Ana" };

// WEB-U-245 (ADR-0039 §6, PROTO-U-038): the gateway's screen notices are quiet lines among the turns, in words, never
// what was typed: the stored ones read, the live ones as they come, each once, in time order.
describe("WEB-U-245 the screen notices", () => {
  it("says each kind in words, with how long and how a hand-back ended", () => {
    const words = (notice: ScreenNoticeView) =>
      screenNoticeWords(notice, english);
    expect(words({ kind: "screen.taken_over", at: "t" })).toBe(
      "You took over the desktop.",
    );
    expect(
      words({
        kind: "screen.handed_back",
        at: "t",
        seconds: 245,
        ended: "hand_back",
      }),
    ).toBe("You handed back the desktop after 4 min.");
    expect(
      words({
        kind: "screen.handed_back",
        at: "t",
        seconds: 12,
        ended: "socket_closed",
      }),
    ).toBe(
      // Stored before 18.6.0, its cause unknown: it blames no page (WEB-U-656).
      "The desktop was handed back when its connection closed, after 12 s.",
    );
    // WEB-U-279: a restart cut the Take over short; how long it was held isn't known, so no time.
    expect(
      words({ kind: "screen.handed_back", at: "t", ended: "restart" }),
    ).toBe("The desktop was handed back when the server restarted.");
    expect(words({ kind: "screen.signed_out", at: "t" })).toBe(
      "The desktop browser's sign-ins were cleared.",
    );
    // WEB-U-259: it clears the browser only, and when it couldn't, or never confirmed, its sign-ins may remain.
    expect(
      words({ kind: "screen.sign_out_failed", at: "t", reason: "not_cleared" }),
    ).toBe(
      "The browser's sign-ins couldn't be cleared, so they may remain. Try again.",
    );
    expect(
      words({ kind: "screen.sign_out_failed", at: "t", reason: "unconfirmed" }),
    ).toBe(
      "Clearing the browser's sign-ins wasn't confirmed, so they may remain. Try again.",
    );
  });

  it("keeps a restart's hand-back with no time (WEB-U-279)", () => {
    const state = apply(emptyTranscript(), {
      type: "screen.notice",
      kind: "screen.handed_back",
      by,
      at: "2026-10-06T03:20:00Z",
      after_seq: 7,
      ended: "restart",
    });
    expect(state.screenNotices).toEqual([
      {
        kind: "screen.handed_back",
        at: "2026-10-06T03:20:00Z",
        ended: "restart",
      },
    ]);
  });

  it("keeps a failed sign-out's reason from the stream (WEB-U-259)", () => {
    const state = apply(emptyTranscript(), {
      type: "screen.notice",
      kind: "screen.sign_out_failed",
      by,
      at: "2026-10-05T10:05:00Z",
      after_seq: 7,
      reason: "unconfirmed",
    });
    expect(state.screenNotices).toEqual([
      {
        kind: "screen.sign_out_failed",
        at: "2026-10-05T10:05:00Z",
        reason: "unconfirmed",
      },
    ]);
  });

  it("keeps a live notice from the stream, never sequenced", () => {
    const state = apply(emptyTranscript(), {
      type: "screen.notice",
      kind: "screen.handed_back",
      by,
      at: "2026-10-05T10:04:00Z",
      after_seq: 7,
      seconds: 240,
      ended: "hand_back",
    });
    expect(state.screenNotices).toEqual([
      {
        kind: "screen.handed_back",
        at: "2026-10-05T10:04:00Z",
        seconds: 240,
        ended: "hand_back",
      },
    ]);
    expect(state.lastSeq).toBe(0);
  });

  it("reads the stored notices and adds the live ones, each once, oldest first", async () => {
    vi.spyOn(api, "screenNotices").mockResolvedValue({
      items: [
        {
          kind: "screen.taken_over",
          by,
          at: "2026-10-05T10:00:00Z",
          after_seq: 5,
        },
      ],
    });
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    );
    const live: ScreenNoticeView[] = [
      { kind: "screen.signed_out", at: "2026-10-05T10:09:00Z" },
      // The same notice the read has: one line, not two.
      { kind: "screen.taken_over", at: "2026-10-05T10:00:00Z" },
      // Later in the same second, with a fraction: after it by time, though before it as text.
      {
        kind: "screen.sign_out_failed",
        at: "2026-10-05T10:00:00.5Z",
        reason: "unconfirmed",
      },
    ];
    const { result } = renderHook(
      () =>
        useScreenLines({
          conversationId: "task-1",
          desktop: true,
          notices: false,
          live,
          connection: "live",
        }),
      { wrapper },
    );
    await waitFor(() => expect(result.current.lines).toHaveLength(3));
    // The latest Take over has no hand-back after it: the task is taken over now.
    expect(result.current.takenOver).toBe(true);
    expect(result.current.lines.map((line) => line.at)).toEqual([
      "2026-10-05T10:00:00Z",
      "2026-10-05T10:00:00.5Z",
      "2026-10-05T10:09:00Z",
    ]);
  });

  // WEB-U-306: a message sent while the task is taken over waits for the hand-back, and the composer says so (ADR-0039 §6).
  it("tells a task taken over now from one handed back, whatever else came after", () => {
    const at = (kind: ScreenNoticeView["kind"], minute: number) => ({
      kind,
      at: `2026-10-05T10:0${minute}:00Z`,
    });
    expect(takenOver([])).toBe(false);
    expect(takenOver([at("screen.taken_over", 1)])).toBe(true);
    expect(
      takenOver([at("screen.taken_over", 1), at("screen.signed_out", 2)]),
    ).toBe(true);
    expect(
      takenOver([at("screen.taken_over", 1), at("screen.handed_back", 2)]),
    ).toBe(false);
    expect(
      takenOver([
        at("screen.taken_over", 1),
        at("screen.handed_back", 2),
        at("screen.taken_over", 3),
      ]),
    ).toBe(true);
  });

  // A UX review before 17.0: handed back by the person, with no run started since, the agent waits for a
  // message; a restart's hand-back was no person's, and a run since then has carried on.
  it("tells when the desktop was handed back and nothing has run since", () => {
    const at = (
      kind: ScreenNoticeView["kind"],
      minute: number,
      extra: Partial<ScreenNoticeView> = {},
    ) => ({ kind, at: `2026-10-05T10:0${minute}:00Z`, ...extra });
    const run = (minute: number) => ({
      startedAt: `2026-10-05T10:0${minute}:00Z`,
    });
    const back = [at("screen.taken_over", 1), at("screen.handed_back", 2)];
    expect(waitsAfterHandBack(null, {})).toBe(false);
    expect(waitsAfterHandBack([], {})).toBe(false);
    expect(waitsAfterHandBack(back, {})).toBe(true);
    expect(waitsAfterHandBack(back, { a: run(0) })).toBe(true);
    expect(waitsAfterHandBack(back, { a: run(3) })).toBe(false);
    expect(waitsAfterHandBack([at("screen.taken_over", 1)], {})).toBe(false);
    expect(
      waitsAfterHandBack(
        [
          at("screen.taken_over", 1),
          at("screen.handed_back", 2, { ended: "restart" }),
        ],
        {},
      ),
    ).toBe(false);
  });

  // ADR-0039 §6, amended 10 Dec 2026 (18.4.0): a run's end leaves the browser as it is, so a sign-in may remain
  // whenever a run or a Take over has used the browser since it was last cleared; when the page can't tell, it may.
  it("tells when the desktop's browser may still hold a sign-in", () => {
    const at = (kind: ScreenNoticeView["kind"], minute: number) => ({
      kind,
      at: `2026-10-05T10:0${minute}:00Z`,
    });
    const run = (start: number, end: number | null) => ({
      startedAt: `2026-10-05T10:0${start}:30Z`,
      finishedAt: end === null ? null : `2026-10-05T10:0${end}:30Z`,
    });
    // The stored notices not read yet: may remain.
    expect(signInMayRemain(null, {})).toBe(true);
    // Nothing has used the browser: no run and no Take over.
    expect(signInMayRemain([], {})).toBe(false);
    // A run ended and nobody took over: what the agent did in the browser is still there.
    expect(signInMayRemain([], { r: run(1, 2) })).toBe(true);
    // A run is going.
    expect(signInMayRemain([], { r: run(1, null) })).toBe(true);
    // Taken over now.
    expect(signInMayRemain([at("screen.taken_over", 1)], {})).toBe(true);
    const handedBack = [
      at("screen.taken_over", 1),
      at("screen.handed_back", 3),
    ];
    // Handed back, no run since.
    expect(signInMayRemain(handedBack, { stopped: run(0, 1) })).toBe(true);
    // The run after the hand-back ended: its end emptied nothing.
    expect(signInMayRemain(handedBack, { next: run(4, 5) })).toBe(true);
    // Cleared after the hand-back and the runs: nothing remains.
    expect(
      signInMayRemain([...handedBack, at("screen.signed_out", 6)], {
        next: run(4, 5),
      }),
    ).toBe(false);
    // A run since the clear may have signed in again.
    expect(
      signInMayRemain([...handedBack, at("screen.signed_out", 4)], {
        next: run(5, 6),
      }),
    ).toBe(true);
    // Cleared during the Take over, then handed back: a sign-in after the clear may remain.
    expect(
      signInMayRemain(
        [
          at("screen.taken_over", 1),
          at("screen.signed_out", 2),
          at("screen.handed_back", 3),
        ],
        {},
      ),
    ).toBe(true);
    // A failed clear changes nothing.
    expect(
      signInMayRemain([...handedBack, at("screen.sign_out_failed", 4)], {}),
    ).toBe(true);
    // A Take over after the clear may have signed in again.
    expect(
      signInMayRemain(
        [
          ...handedBack,
          at("screen.signed_out", 4),
          at("screen.taken_over", 6),
          at("screen.handed_back", 7),
        ],
        {},
      ),
    ).toBe(true);
  });

  // WEB-U-476 (ADR-0039 §6, amended for 18.0 and on 10 Dec 2026): the task's switch turned off empties the browser,
  // at once between runs and at the end of the run it fell in, unless the switch went on again before that end.
  it("counts the switch turned off as a clear, at once or at its run's end (WEB-U-476)", () => {
    const at = (kind: ScreenNoticeView["kind"], minute: number) => ({
      kind,
      at: `2026-11-16T10:${String(minute).padStart(2, "0")}:00Z`,
    });
    const run = (start: number, end: number | null) => ({
      startedAt: `2026-11-16T10:${String(start).padStart(2, "0")}:30Z`,
      finishedAt:
        end === null
          ? null
          : `2026-11-16T10:${String(end).padStart(2, "0")}:30Z`,
    });
    const signedIn = [
      at("screen.sign_in_kept", 1),
      at("screen.taken_over", 2),
      at("screen.handed_back", 3),
    ];
    // Kept, and the run after the hand-back ended: the sign-in is still there.
    expect(signInMayRemain(signedIn, { next: run(4, 5) })).toBe(true);
    // Turned off between runs: emptied at once.
    expect(
      signInMayRemain([...signedIn, at("screen.sign_in_released", 6)], {
        next: run(4, 5),
      }),
    ).toBe(false);
    // Turned off during a run that is still going: not emptied yet.
    expect(
      signInMayRemain([...signedIn, at("screen.sign_in_released", 5)], {
        next: run(4, null),
      }),
    ).toBe(true);
    // Turned off during a run: that run's end emptied it.
    expect(
      signInMayRemain([...signedIn, at("screen.sign_in_released", 5)], {
        next: run(4, 6),
      }),
    ).toBe(false);
    // Turned off during a run and on again before its end: nothing was emptied.
    expect(
      signInMayRemain(
        [
          ...signedIn,
          at("screen.sign_in_released", 5),
          at("screen.sign_in_kept", 6),
        ],
        { next: run(4, 7) },
      ),
    ).toBe(true);
    // A run after the release keeps what it did, as every run's end does.
    expect(
      signInMayRemain([...signedIn, at("screen.sign_in_released", 6)], {
        next: run(4, 5),
        later: run(7, 8),
      }),
    ).toBe(true);
    // Kept, but cleared from the panel after the hand-back, and nothing since: nothing remains.
    expect(signInMayRemain([...signedIn, at("screen.signed_out", 4)], {})).toBe(
      false,
    );
  });

  it("reads nothing for a task without a desktop, no notice in its read and no live notice", () => {
    const read = vi.spyOn(api, "screenNotices");
    const cache = new QueryClient();
    renderHook(
      () =>
        useScreenLines({
          conversationId: "task-2",
          desktop: false,
          notices: false,
          live: [],
          connection: "live",
        }),
      {
        wrapper: ({ children }: { children: ReactNode }) => (
          <QueryClientProvider client={cache}>{children}</QueryClientProvider>
        ),
      },
    );
    expect(read).not.toHaveBeenCalled();
  });

  // WEB-U-936 (18.7.1): the next message may be a watcher's own, not the person's.
  it("gives an administrator's stop its words", () => {
    expect(
      screenNoticeWords({ kind: "sandbox.stopped", at: "t" }, english),
    ).toBe(
      "An administrator stopped this task's sandbox. It starts again with the next message.",
    );
  });
});

// WEB-U-656 (ADR-0039 §6, amended 19 Dec 2026): a hand-back notice says what ended the Take over, one sentence each,
// with the time but for a restart. Never "when its page closed" for a desktop that ended under the person.
describe("WEB-U-656 a hand-back says why the Take over ended", () => {
  const words = (
    ended: NonNullable<ScreenNoticeView["ended"]>,
    why?: ScreenNoticeView["why"],
  ) =>
    screenNoticeWords(
      {
        kind: "screen.handed_back",
        at: "t",
        seconds: 245,
        ended,
        ...(why === undefined ? {} : { why }),
      },
      english,
    );

  it.each([
    ["hand_back", undefined, "You handed back the desktop after 4 min."],
    [
      "page_closed",
      undefined,
      "The desktop was handed back when its page closed or lost its connection, after 4 min.",
    ],
    [
      "sandbox_ended",
      "lost",
      "The desktop stopped unexpectedly after 4 min, which ended the Take over.",
    ],
    [
      "sandbox_ended",
      "environment_changed",
      "The desktop was replaced after 4 min because the task's environment changed, which ended the Take over.",
    ],
    [
      "sandbox_ended",
      "other",
      "The desktop stopped after 4 min, which ended the Take over.",
    ],
    [
      "access_changed",
      undefined,
      "The Take over ended after 4 min because access to this task changed.",
    ],
    [
      "bridge_lost",
      undefined,
      "The desktop's screen stopped answering, which ended the Take over after 4 min.",
    ],
    [
      "socket_closed",
      undefined,
      "The desktop was handed back when its connection closed, after 4 min.",
    ],
  ] as const)("%s %s", (ended, why, sentence) => {
    expect(words(ended, why)).toBe(sentence);
  });

  it("says a restart without a time", () => {
    expect(
      screenNoticeWords(
        { kind: "screen.handed_back", at: "t", ended: "restart" },
        english,
      ),
    ).toBe("The desktop was handed back when the server restarted.");
  });

  it("never says the page closed for a desktop that ended, nor a sandbox end without a why", () => {
    for (const why of ["lost", "environment_changed", "other"] as const)
      expect(words("sandbox_ended", why)).not.toMatch(/page closed/);
    // A why the page doesn't know (a newer gateway) reads as the plain stop.
    expect(
      words("sandbox_ended", "unknown" as unknown as ScreenNoticeView["why"]),
    ).toBe("The desktop stopped after 4 min, which ended the Take over.");
  });

  it("says a cause newer than this page as a neutral end (WEB-U-682)", () => {
    expect(words("newer")).toBe("The Take over ended after 4 min.");
  });

  it("keeps control while the desktop's screen reconnects, and says so on the panel", () => {
    const held = screenState(
      { kind: "control", ready: true, resetOk: true, screenAway: false },
      {
        type: "control",
        holder: "you",
        ready: true,
        resetOk: true,
        screenAway: true,
      },
    );
    expect(held).toEqual({
      kind: "control",
      ready: true,
      resetOk: true,
      screenAway: true,
    });
    expect(english(statusKey(held, false, false, false))).toBe(
      "Reconnecting to the desktop's screen… You keep control.",
    );
    // Back: control as it was, the usual words.
    const back = screenState(held, {
      type: "control",
      holder: "you",
      ready: true,
      resetOk: true,
      screenAway: false,
    });
    expect(english(statusKey(back, false, false, false))).toBe(
      english("screen.control"),
    );
  });

  it("tells another tab, opened during the wait, at once who holds the screen and that it is reconnecting", () => {
    const away = screenState(
      { kind: "connecting" },
      {
        type: "control",
        holder: "other",
        ready: true,
        resetOk: true,
        screenAway: true,
      },
    );
    expect(away).toEqual({ kind: "other", screenAway: true });
    expect(english(statusKey(away, false, false, false))).toBe(
      "Another tab of yours has control. Reconnecting to the desktop's screen…",
    );
    // The bridge pairs: the usual words for a tab that doesn't hold the screen.
    const paired = screenState(away, {
      type: "control",
      holder: "other",
      ready: true,
      resetOk: true,
      screenAway: false,
    });
    expect(english(statusKey(paired, false, false, false))).toBe(
      english("screen.otherTab"),
    );
    // The 60 s run out: the tab is closed as unavailable and tries again, and the hand-back's notice says why.
    const ended = screenState(away, {
      type: "close",
      code: 4409,
      reason: "screen_unavailable",
    });
    expect(english(statusKey(ended, false, false, false))).toBe(
      english("screen.unavailable"),
    );
    expect(words("bridge_lost")).toBe(
      "The desktop's screen stopped answering, which ended the Take over after 4 min.",
    );
  });
});
