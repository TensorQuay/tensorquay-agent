import { describe, expect, it, vi } from "vitest";

import { conversationId, frame, ready, runId } from "../test/frames";
import { Source } from "../test/stream-store";

import { TranscriptStore } from "./store";

const path = `/api/v1/conversations/${conversationId}/events?stream=1&protocol=1`;
const text = (seq: number, words: string) =>
  frame(seq, { type: "text.delta", text: words });

/** A store on streams the test holds, whose waits the test ends and whose reads answer `pages`. */
function setup(
  read?: (after: number) => Promise<unknown>,
  more: { onAwake?: () => void } = {},
) {
  const sources: Source[] = [];
  const urls: string[] = [];
  const waits: { run: () => void; stopped: boolean }[] = [];
  const store = new TranscriptStore({
    open: (url) => {
      const source = new Source();
      sources.push(source);
      urls.push(url);
      return source;
    },
    schedule: () => 1,
    cancel: vi.fn(),
    now: () => 0,
    wait: (run) => waits.push({ run, stopped: false }),
    stopWaiting: (handle) => {
      const wait = waits[handle - 1];
      if (wait) wait.stopped = true;
    },
    ...(read ? { read, readRecord: () => Promise.reject(new Error()) } : {}),
    ...more,
  });
  store.connect(conversationId);
  /** Ends every wait that still goes, as if long time passed. */
  const pass = () => {
    for (const wait of waits.splice(0)) if (!wait.stopped) wait.run();
  };
  return { store, sources, urls, pass };
}
const words = (store: TranscriptStore) =>
  store
    .getSnapshot()
    .transcript.items.map((item) => ("text" in item ? item.text : ""))
    .join("|");

describe("WEB-U-961 a task's stream rests and goes on from where it was", () => {
  it("closes the stream, opens none by itself, and then asks for what came after the last event", () => {
    const { store, sources, urls, pass } = setup();
    sources[0]?.send(text(1, "a"));
    sources[0]?.send(text(2, "b"));
    store.rest();
    expect(sources[0]?.close).toHaveBeenCalledOnce();
    pass();
    expect(urls).toEqual([path]);
    store.wake();
    expect(urls).toEqual([path, `${path}&after=2`]);
    sources[1]?.dispatchEvent(new Event("open"));
    sources[1]?.send(ready);
    // What it has already comes again, and counts once.
    sources[1]?.send(text(2, "b"));
    sources[1]?.send(text(3, "c"));
    expect(words(store)).toBe("abc");
    expect(store.getSnapshot().connection).toBe("live");
    store.dispose();
  });

  it("knows a run that ended while it rested", () => {
    const { store, sources } = setup();
    sources[0]?.send(frame(1, { type: "run.started", run_id: runId }));
    expect(store.getSnapshot().transcript.run.status).toBe("running");
    store.rest();
    store.wake();
    sources[1]?.send(frame(2, { type: "run.completed", run_id: runId }));
    expect(store.getSnapshot().transcript.run.status).toBe("completed");
    store.dispose();
  });

  it("loads from the start when it rested before anything had come", () => {
    const { store, sources, urls } = setup();
    store.rest();
    store.wake();
    expect(urls).toEqual([path, path]);
    sources[1]?.send(text(1, "a"));
    expect(words(store)).toBe("a");
    store.dispose();
  });

  it("opens no stream at rest when a read of the events was on its way", async () => {
    let answer: (page: unknown) => void = () => undefined;
    const read = vi.fn(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const { store, sources, urls, pass } = setup(read);
    sources[0]?.send(text(1, "a"));
    // The next stream neither opens nor fails, so its events are read without it.
    sources[0]?.send(text(3, "c"));
    expect(urls).toHaveLength(2);
    pass();
    expect(read).toHaveBeenCalledWith(1);
    store.rest();
    answer({ items: [text(2, "b")], next_after: null });
    await vi.waitFor(() => expect(words(store)).toBe("ab"));
    await Promise.resolve();
    expect(urls).toHaveLength(2);
    store.wake();
    expect(urls[2]).toBe(`${path}&after=2`);
    store.dispose();
  });

  // Found by a review on 1 Jan 2027: what the stream never replays, such as a site that was refused, stayed unread.
  it("says so once it is open again, so that the page reads what no stream replays", () => {
    const onAwake = vi.fn();
    const { store, sources } = setup(undefined, { onAwake });
    sources[0]?.dispatchEvent(new Event("open"));
    store.rest();
    store.wake();
    expect(onAwake).not.toHaveBeenCalled();
    sources[1]?.dispatchEvent(new Event("open"));
    expect(onAwake).toHaveBeenCalledOnce();
    // A drop later on is the page's own matter, as before.
    sources[1]?.dispatchEvent(new Event("error"));
    sources[1]?.dispatchEvent(new Event("open"));
    expect(onAwake).toHaveBeenCalledOnce();
    store.dispose();
  });

  it("wakes once, and not after its page is gone", () => {
    const { store, urls } = setup();
    store.wake();
    expect(urls).toHaveLength(1);
    store.rest();
    store.dispose();
    store.wake();
    expect(urls).toHaveLength(1);
  });
});
