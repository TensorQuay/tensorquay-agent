import { describe, expect, it, vi } from "vitest";

import { english } from "../i18n/translate";
import { conversationId, frame, ready, transcriptFrames } from "../test/frames";
import { setup, Source } from "../test/stream-store";

import { noticeText } from "./notice-copy";
import { emptyTranscript } from "./reducer";
import {
  CATCH_UP_WAIT_MS,
  REPLAY_HOLD_MAX_MS,
  STREAM_OPEN_WAIT_MS,
  TranscriptStore,
} from "./store";

/** A task page's store: a first load holds its replay back (WEB-U-580); notices, frames and waits on request. */
function firstLoad() {
  const sources: Source[] = [];
  const scheduled: FrameRequestCallback[] = [];
  const waits: { run: () => void; ms: number; stopped: boolean }[] = [];
  const read = vi.fn<(after: number) => Promise<unknown>>();
  const readRecord = vi.fn<() => Promise<unknown>>();
  const store = new TranscriptStore({
    open: () => {
      const source = new Source();
      source.readyState = 0;
      sources.push(source);
      return source;
    },
    schedule: (callback) => {
      scheduled.push(callback);
      return scheduled.length;
    },
    cancel: vi.fn(),
    later: () => 0,
    stopLater: () => undefined,
    wait: (run, ms) => waits.push({ run, ms, stopped: false }) - 1,
    stopWaiting: (handle) => {
      const wait = waits[handle];
      if (wait) wait.stopped = true;
    },
    random: () => 0.5,
    read,
    readRecord,
    hold: REPLAY_HOLD_MAX_MS,
  });
  const notices = vi.fn();
  store.subscribe(notices);
  store.connect(conversationId);
  const source = () => {
    const last = sources.at(-1);
    if (!last) throw new Error("no source");
    return last;
  };
  const open = () => {
    source().readyState = 1;
    source().dispatchEvent(new Event("open"));
  };
  const send = (items: readonly unknown[]) => {
    for (const item of items) source().send(item);
  };
  const flush = () => {
    for (const callback of scheduled.splice(0)) callback(0);
  };
  const elapse = (ms: number) => {
    const pending = waits
      .filter((wait) => !wait.stopped && wait.ms === ms)
      .at(-1);
    if (!pending) throw new Error("No such wait is pending: " + String(ms));
    pending.stopped = true;
    pending.run();
  };
  const shown = () => store.getSnapshot().transcript.lastSeq;
  return {
    store,
    source,
    open,
    send,
    flush,
    elapse,
    notices,
    read,
    readRecord,
    waits,
    shown,
  };
}
const history = transcriptFrames.slice(1);
const historyEnd = Math.max(
  ...history.flatMap((item) => (item.type === "event" ? [item.seq] : [])),
);
/** The gateway closes a replayed history with the task's current state. */
const closing = { ...ready, resumed: true };
const ran = "2026-01-01T00:00:10Z";

// TEST-PLAN WEB-U-580 (18.5.1): the Product Owner opened an existing task and saw it run from its beginning to its end (15 Dec
// 2026). The stream replays a task's history a page at a time, and the page showed each part as it came.
describe("WEB-U-580 a first load shows the replayed history at once", () => {
  it("reads as loading until the replay's closing session frame, then shows it all in one notice", () => {
    const h = firstLoad();
    h.store.record("completed", ran);
    h.open();
    h.send([ready]);
    h.flush();
    h.notices.mockClear();
    h.send(history);
    h.flush();
    expect(h.notices).not.toHaveBeenCalled();
    expect(h.store.getSnapshot().connection).toBe("connecting");
    expect(h.shown()).toBe(0);
    expect(h.store.getSnapshot()).toBe(h.store.getSnapshot());
    h.send([closing]);
    h.flush();
    expect(h.notices).toHaveBeenCalledOnce();
    expect(h.shown()).toBe(historyEnd);
    expect(h.store.getSnapshot().connection).toBe("live");
    expect(
      h.waits.find((wait) => wait.ms === REPLAY_HOLD_MAX_MS)?.stopped,
    ).toBe(true);
    // What comes live shows as it comes.
    h.send([{ ...ready, sandbox: { backend: "docker", state: "queued" } }]);
    expect(h.store.getSnapshot().transcript.sandbox).toBe("queued");
    h.store.dispose();
  });

  it.each([["idle"], [undefined]])(
    "never holds a task whose record says it never ran (%s)",
    (status) => {
      const h = firstLoad();
      h.store.record(status, ran);
      h.open();
      h.send([ready, history[0]]);
      expect(h.shown()).toBe(1);
      h.store.dispose();
    },
  );

  it("shows what it has at a stream error, a gap, an unreadable frame or the bound", () => {
    const ends: [string, (h: ReturnType<typeof firstLoad>) => void][] = [
      ["a stream error", (h) => h.source().dispatchEvent(new Event("error"))],
      ["a gap", (h) => h.send([frame(9, { type: "text.delta", text: "x" })])],
      ["an unreadable frame", (h) => h.send([{ type: "event", seq: "four" }])],
      ["the bound", (h) => h.elapse(REPLAY_HOLD_MAX_MS)],
    ];
    for (const [name, end] of ends) {
      const h = firstLoad();
      h.store.record("completed", ran);
      h.open();
      h.send([ready, ...history.slice(0, 3)]);
      expect(h.shown(), name).toBe(0);
      end(h);
      expect(h.shown(), name).toBe(3);
      h.flush();
      expect(h.notices, name).toHaveBeenCalled();
      h.store.dispose();
    }
  });

  // The gateway says that the latest message failed right after the stream's first frame, before the history.
  it("goes on holding at an error frame", () => {
    const h = firstLoad();
    h.store.record("completed", ran);
    h.open();
    const notice = {
      type: "error",
      code: "runtime_start_failed",
      message: "",
      retryable: true,
    };
    h.send([ready, notice]);
    h.flush();
    h.notices.mockClear();
    h.send(history);
    h.flush();
    expect(h.notices).not.toHaveBeenCalled();
    expect(h.shown()).toBe(0);
    h.send([{ ...closing, sandbox: { backend: "docker", state: "failed" } }]);
    h.flush();
    expect(h.notices).toHaveBeenCalledOnce();
    expect(h.shown()).toBe(historyEnd);
    h.store.dispose();
  });

  it("goes on holding a replay that still moves when the record says its run ended, and catches up on one that stopped", () => {
    const h = firstLoad();
    h.read.mockResolvedValue({ items: [], next_after: null });
    const started = history.findIndex(
      (item) => item.type === "event" && item.event.type === "run.started",
    );
    h.store.record("running", ran);
    h.open();
    h.send([ready, ...history.slice(0, started + 1)]);
    // Read again in the middle of a long run's replay.
    h.store.record("completed", ran);
    h.send(history.slice(started + 1, started + 2));
    h.elapse(CATCH_UP_WAIT_MS);
    expect(h.read).not.toHaveBeenCalled();
    expect(h.shown()).toBe(0);
    h.elapse(CATCH_UP_WAIT_MS);
    expect(h.read).toHaveBeenCalledOnce();
    expect(h.shown()).toBe(started + 2);
    h.store.dispose();
  });

  it("shows nothing of one task while it holds another's replay", () => {
    const h = firstLoad();
    h.store.record("idle", ran);
    h.open();
    h.send([{ ...ready, sandbox: { backend: "docker", state: "queued" } }]);
    h.store.dispose();
    h.store.connect(conversationId);
    expect(h.store.getSnapshot().transcript.sandbox).toBe("queued");
    h.store.connect("0195d8c0-0000-7000-8000-0000000000aa");
    expect(h.store.getSnapshot()).toEqual({
      transcript: emptyTranscript(),
      connection: "connecting",
    });
    h.store.dispose();
  });

  it("shows what a catch-up read brings when the stream never opens", async () => {
    const h = firstLoad();
    h.store.record("completed", ran);
    h.read
      .mockResolvedValueOnce({ items: history, next_after: historyEnd })
      .mockResolvedValueOnce({ items: [], next_after: null });
    h.elapse(STREAM_OPEN_WAIT_MS);
    for (let i = 0; i < 8; i += 1) await Promise.resolve();
    expect(h.shown()).toBe(historyEnd);
    h.store.dispose();
  });

  it("goes on holding when the page's effect runs again before the replay ends", () => {
    const h = firstLoad();
    h.store.record("completed", ran);
    h.open();
    h.send([ready, ...history.slice(0, 3)]);
    h.store.dispose();
    h.store.connect(conversationId);
    h.store.record("completed", ran);
    h.open();
    h.send([ready, ...history]);
    expect(h.shown()).toBe(0);
    h.send([closing]);
    expect(h.shown()).toBe(historyEnd);
    h.store.dispose();
  });

  it("never holds again once it shows the task, and a store without a hold shows frames as they come", () => {
    const h = firstLoad();
    h.store.record("completed", ran);
    h.open();
    h.send([ready, ...history, closing]);
    expect(h.shown()).toBe(historyEnd);
    // The page's effect runs again on the same store: the task is already shown.
    h.store.dispose();
    h.store.connect(conversationId);
    h.open();
    h.send([{ ...ready, sandbox: { backend: "docker", state: "queued" } }]);
    expect(h.store.getSnapshot().transcript.sandbox).toBe("queued");
    h.store.dispose();

    const plain = setup();
    plain.sources[0]?.send(ready);
    plain.sources[0]?.send(history[0]);
    expect(plain.store.getSnapshot().transcript.lastSeq).toBe(1);
    plain.store.dispose();
  });
});

// The gateway tells a stream opened after a message failed to start why, before it replays the history; the replayed
// runs cleared those words, so a page opened again showed the failure only in its header (found 15 Dec 2026 at 18.5.0).
describe("WEB-U-611 why the latest message failed outlives the replay", () => {
  const notice = {
    type: "error",
    code: "runtime_start_failed",
    message: "The last message was not delivered.",
    retryable: true,
  };
  const at = (state: string) => ({
    ...closing,
    sandbox: { backend: "docker", state },
  });
  const words = (store: TranscriptStore) => {
    const { banner } = store.getSnapshot().transcript;
    return banner && noticeText(banner, english);
  };
  const said = /agent stopped while starting/;

  it("shows the words once the history is there, on a first load and on one without a hold", () => {
    const h = firstLoad();
    h.store.record("completed", ran);
    h.open();
    h.send([at("failed"), notice, ...history, at("failed")]);
    expect(words(h.store)).toMatch(said);
    h.store.dispose();

    const { store, sources } = setup();
    for (const item of [at("failed"), notice, ...history])
      sources[0]?.send(item);
    expect(words(store)).toBeNull();
    sources[0]?.send(at("failed"));
    expect(words(store)).toMatch(said);
    store.dispose();
  });

  it("drops them when the task no longer stands so at the replay's end, or at a later failure of its own", () => {
    const { store, sources } = setup();
    for (const item of [at("failed"), notice, ...history, at("creating")])
      sources[0]?.send(item);
    expect(words(store)).toBeNull();
    sources[0]?.send(at("failed"));
    expect(words(store)).toBeNull();
    store.dispose();
  });

  it("counts the failure once, so a message sent while the page loads isn't taken for the failed one", () => {
    const { store, sources } = setup();
    for (const item of [at("failed"), notice, ...history, at("failed")])
      sources[0]?.send(item);
    expect(store.getSnapshot().transcript.actionFailure?.generation).toBe(1);
    store.dispose();
  });

  it("keeps nothing of one stream for the next", () => {
    const { store, sources } = setup();
    for (const item of [at("failed"), notice, ...history.slice(0, 2)])
      sources[0]?.send(item);
    // The first stream dropped in the middle of its replay. The next one opens with nothing said.
    sources[0]?.send(frame(99, { type: "text.delta", text: "x" }));
    expect(sources).toHaveLength(2);
    sources[1]?.send(at("failed"));
    for (const item of history.slice(2)) sources[1]?.send(item);
    sources[1]?.send(at("failed"));
    expect(words(store)).toBeNull();
    store.dispose();
  });

  it("keeps nothing of a stream that the browser itself opens again", () => {
    const { store, sources } = setup();
    for (const item of [at("failed"), notice, ...history.slice(0, 2)])
      sources[0]?.send(item);
    sources[0]?.dispatchEvent(new Event("error"));
    sources[0]?.dispatchEvent(new Event("open"));
    for (const item of [at("failed"), ...history.slice(2), at("failed")])
      sources[0]?.send(item);
    expect(words(store)).toBeNull();
    store.dispose();
  });

  it("says again only what the stream opened with, never an error that came later", () => {
    const { store, sources } = setup();
    for (const item of [at("ready"), history[0], notice])
      sources[0]?.send(item);
    expect(words(store)).toMatch(said);
    // The next message went out, and its environment failed for a reason the gateway hasn't given yet.
    for (const item of history.slice(1)) sources[0]?.send(item);
    sources[0]?.send(at("failed"));
    expect(words(store)).toBeNull();
    store.dispose();
  });
});

// TEST-PLAN WEB-U-617 (18.5.1): while a long history replays, the transcript's last run is an old one passing by. The header,
// the box and Stop took it for the run that goes, so Stop went out for a run that had ended and did nothing.
describe("WEB-U-617 what goes on now while a first load's history replays", () => {
  const busy = { ...ready, sandbox: { backend: "docker", state: "busy" } };
  const opened = (record = "running") => {
    const h = firstLoad();
    h.store.record(record, ran);
    h.open();
    h.send([busy]);
    h.flush();
    return h;
  };
  const now = (h: ReturnType<typeof firstLoad>) =>
    h.store.getSnapshot().opening;

  it("is what the stream's opening frame says, at once and whatever passes by, until the replay's end", () => {
    const h = opened();
    expect(h.notices).toHaveBeenCalledOnce();
    expect(now(h)?.sandbox).toBe("busy");
    expect(now(h)?.run).toEqual({ id: null, status: "running" });
    const first = now(h);
    for (const item of history) {
      h.send([item]);
      expect(now(h)).toBe(first);
    }
    // The bound shows the history as it comes; it isn't the history's end.
    h.elapse(REPLAY_HOLD_MAX_MS);
    expect(h.shown()).toBe(historyEnd);
    expect(now(h)).toBe(first);
    h.send([{ ...closing, sandbox: busy.sandbox }]);
    expect(now(h)).toBeUndefined();
    h.store.dispose();
  });

  it("keeps why the latest message failed, which the gateway says before the history", () => {
    const h = opened("failed");
    h.send([
      {
        type: "error",
        code: "runtime_start_failed",
        message: "",
        retryable: true,
      },
      ...history,
    ]);
    expect(now(h)?.banner).not.toBeNull();
    h.store.dispose();
  });

  it("goes on over a stream that drops in the middle, as the new stream's opening frame says", () => {
    const h = opened();
    h.send(history.slice(0, 3));
    h.source().dispatchEvent(new Event("error"));
    expect(now(h)?.sandbox).toBe("busy");
    h.send([{ type: "error", code: "seq_gap", message: "", retryable: true }]);
    h.open();
    h.send([ready]);
    expect(now(h)?.run).toEqual({ id: null, status: "idle" });
    h.send(history.slice(3));
    expect(now(h)).toBeDefined();
    h.send([closing]);
    expect(now(h)).toBeUndefined();
    h.store.dispose();
  });

  // The browser opens a dropped stream again by itself, on the same source.
  const reconnect = (h: ReturnType<typeof firstLoad>) => {
    h.source().dispatchEvent(new Event("error"));
    h.source().dispatchEvent(new Event("open"));
  };

  it("goes on over a drop that the browser itself reconnects", () => {
    const h = opened();
    h.send(history.slice(0, 3));
    reconnect(h);
    h.send([busy]);
    for (const item of history.slice(3)) {
      expect(now(h)?.run).toEqual({ id: null, status: "running" });
      h.send([item]);
    }
    h.send([{ ...closing, sandbox: busy.sandbox }]);
    expect(now(h)).toBeUndefined();
    h.store.dispose();
  });

  // After a drop the next stream may have nothing left to replay, and the gateway closes that with nothing: live events
  // follow its opening at once, or nothing does. The task's record names the run that goes: the history is in when the
  // transcript has come to it.
  const going = "r-900";
  const started = [
    frame(historyEnd + 1, {
      type: "message.user",
      text: "Go on",
      attachments: [],
    }),
    frame(historyEnd + 2, { type: "run.started", run_id: going }),
  ];
  const asked = async (h: ReturnType<typeof firstLoad>, record: object) => {
    h.readRecord.mockResolvedValueOnce({ last_activity_at: ran, ...record });
    const before = h.readRecord.mock.calls.length;
    h.elapse(CATCH_UP_WAIT_MS);
    await vi.waitFor(() =>
      expect(h.readRecord).toHaveBeenCalledTimes(before + 1),
    );
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
  };

  // What goes on can change while a slow line still brings the history: the record says so.
  it.each([
    [
      "a message sent into an idle task starts a run",
      ready,
      { run_status: "running", run_id: going },
      { id: going, status: "running" },
      "busy",
    ],
    [
      "the next run starts after Send now",
      busy,
      { run_status: "running", run_id: going },
      { id: going, status: "running" },
      "busy",
    ],
    [
      "another window stops the run",
      busy,
      { run_status: "cancelled" },
      { id: null, status: "cancelled" },
      "ready",
    ],
    [
      "the task still waits for its place",
      { ...ready, sandbox: { backend: "docker", state: "queued" } },
      { run_status: "completed" },
      { id: null, status: "completed" },
      "queued",
    ],
  ] as const)(
    "follows the task's record on a first load: %s",
    async (_, first, record, run, sandbox) => {
      const h = firstLoad();
      h.store.record("completed", ran);
      h.open();
      h.send([first]);
      h.flush();
      h.notices.mockClear();
      await asked(h, record);
      h.flush();
      expect(h.notices).toHaveBeenCalledOnce();
      expect(now(h)).toMatchObject({ run, sandbox });
      expect(now(h)?.lastSeq).toBeGreaterThan(0);
      expect(h.shown()).toBe(0);
      // It goes on following, and only the replay's end ends it.
      h.send(history);
      await asked(h, { run_status: "running", run_id: "r-901" });
      expect(now(h)?.run).toEqual({ id: "r-901", status: "running" });
      await asked(h, { run_status: "completed" });
      await asked(h, { run_status: "completed" });
      expect(now(h)?.run.status).toBe("completed");
      h.send([closing]);
      expect(now(h)).toBeUndefined();
      h.store.dispose();
    },
  );

  it.each([
    ["live events follow at once", [{ type: "text.delta", text: "On it" }]],
    ["nothing follows", []],
  ] as const)(
    "ends when the drop left nothing to replay: %s",
    async (_, live) => {
      const h = opened();
      h.send([...history, ...started]);
      reconnect(h);
      h.send([busy, ...live.map((event) => frame(historyEnd + 3, event))]);
      expect(now(h)).toBeDefined();
      await asked(h, { run_status: "running", run_id: going });
      expect(now(h)).toBeUndefined();
      expect(h.store.getSnapshot().transcript.run.id).toBe(going);
      expect(h.read).not.toHaveBeenCalled();
      h.store.dispose();
    },
  );

  it("ends on a quiet stream when no run goes any more", async () => {
    const h = opened("completed");
    h.send(history);
    reconnect(h);
    h.send([ready]);
    await asked(h, { run_status: "completed" });
    expect(now(h)).toBeUndefined();
    h.store.dispose();
  });

  it("goes on, and asks again, while old runs still pass by or the record can't be read", async () => {
    const h = opened();
    h.send(history.slice(0, 3));
    reconnect(h);
    h.send([busy, ...history.slice(3, 5)]);
    await asked(h, { run_status: "running", run_id: going });
    expect(now(h)).toBeDefined();
    h.readRecord.mockRejectedValueOnce(new Error("offline"));
    h.elapse(CATCH_UP_WAIT_MS);
    await vi.waitFor(() => expect(h.readRecord).toHaveBeenCalledTimes(2));
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
    expect(now(h)).toBeDefined();
    h.send([...history.slice(5), ...started]);
    await asked(h, { run_status: "running", run_id: going });
    expect(now(h)).toBeUndefined();
    h.store.dispose();
  });

  // Found by the review of this fix: the run's last events follow the opening, so the opening isn't the last word.
  it("ends when the run ended right after a drop that left nothing to replay", async () => {
    const h = opened();
    h.send([...history, ...started]);
    reconnect(h);
    h.send([
      busy,
      frame(historyEnd + 3, { type: "text.delta", text: "Done." }),
      frame(historyEnd + 4, { type: "run.completed", run_id: going }),
    ]);
    await asked(h, { run_status: "completed" });
    expect(now(h)).toBeDefined();
    await asked(h, { run_status: "completed" });
    expect(now(h)).toBeUndefined();
    h.store.dispose();
  });

  it("goes on while the history moves, also when no run goes", async () => {
    const h = opened("completed");
    h.send(history.slice(0, 3));
    reconnect(h);
    h.send([ready, ...history.slice(3, 5)]);
    await asked(h, { run_status: "completed" });
    expect(now(h)).toBeDefined();
    h.send(history.slice(5, 7));
    await asked(h, { run_status: "completed" });
    expect(now(h)).toBeDefined();
    h.store.dispose();
  });

  it("takes no answer about one task for another", async () => {
    const h = opened();
    h.send([...history, ...started]);
    reconnect(h);
    h.send([busy]);
    let answer: (record: unknown) => void = () => undefined;
    h.readRecord.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    h.elapse(CATCH_UP_WAIT_MS);
    h.store.connect("0195d8c0-0000-7000-8000-0000000000aa");
    h.store.record("running", ran);
    h.open();
    h.send([busy]);
    expect(now(h)).toBeDefined();
    answer({ run_status: "completed", last_activity_at: ran });
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
    expect(now(h)?.run).toEqual({ id: null, status: "running" });
    h.store.dispose();
  });

  it("asks nothing more after the page was left", async () => {
    const h = opened();
    h.send(history.slice(0, 3));
    reconnect(h);
    h.send([busy]);
    await asked(h, { run_status: "running", run_id: going });
    const pending = h.waits.filter((wait) => !wait.stopped);
    h.store.dispose();
    for (const wait of pending) wait.run();
    expect(h.readRecord).toHaveBeenCalledOnce();
  });

  it("asks once per stream, and no more once the history is in", () => {
    const h = opened();
    h.send(history.slice(0, 3));
    reconnect(h);
    h.send([busy]);
    const first = h.waits.find((wait) => wait.ms === CATCH_UP_WAIT_MS);
    reconnect(h);
    h.send([busy]);
    first?.run();
    expect(h.readRecord).not.toHaveBeenCalled();
    h.send([...history.slice(3), { ...closing, sandbox: busy.sandbox }]);
    h.elapse(CATCH_UP_WAIT_MS);
    expect(h.readRecord).not.toHaveBeenCalled();
    h.store.dispose();
  });

  it("ends with a read of the events up to their end, not with one that fails", async () => {
    for (const [answer, ended] of [
      [{ items: [], next_after: null }, true],
      [new Error("offline"), false],
    ] as const) {
      const h = opened();
      if (answer instanceof Error) h.read.mockRejectedValue(answer);
      else h.read.mockResolvedValue(answer);
      const started = history.findIndex(
        (item) => item.type === "event" && item.event.type === "run.started",
      );
      h.send(history.slice(0, started + 1));
      h.store.record("completed", ran);
      h.elapse(CATCH_UP_WAIT_MS);
      await vi.waitFor(() => expect(h.read).toHaveBeenCalledOnce());
      await Promise.resolve();
      expect(now(h) === undefined, String(ended)).toBe(ended);
      h.store.dispose();
    }
  });

  // The page stands still then, at an old run: Stop would go out for that one.
  it("goes on, and follows the record, after the stream gave up in the middle of the history", async () => {
    const h = opened();
    h.send(history.slice(0, 3));
    h.source().dispatchEvent(new Event("error"));
    h.send([busy, { type: "event", seq: "four" }]);
    expect(h.store.getSnapshot().connection).toBe("closed");
    expect(now(h)?.run).toEqual({ id: null, status: "running" });
    await asked(h, { run_status: "running", run_id: going });
    await asked(h, { run_status: "completed" });
    await asked(h, { run_status: "completed" });
    expect(now(h)?.run).toEqual({ id: null, status: "completed" });
    h.store.dispose();
  });

  it("never stands for a task that never ran, or for another task", () => {
    const idle = opened("idle");
    expect(now(idle)).toBeUndefined();
    idle.store.dispose();
    const other = opened();
    other.store.connect("0195d8c0-0000-7000-8000-0000000000aa");
    expect(now(other)).toBeUndefined();
    other.open();
    expect(now(other)).toBeUndefined();
    other.store.dispose();
  });
});
