import { describe, expect, it, vi } from "vitest";

import { createServerClock } from "../api/server-clock";
import { Transport } from "../api/transport";
import { frame, ready, runId, conversationId } from "../test/frames";
import { Source } from "../test/stream-store";

import { runPresentation } from "./run-status";
import { REPLAY_HOLD_MAX_MS, TranscriptStore } from "./store";

const started = frame(1, { type: "run.started", run_id: runId });
const step = frame(2, { type: "step.started", step: 1, attempt: 1 });
const stamp = Date.parse(started.ts);

/** A task page's first load, on the reader's clock `now()`; the server's own offset as its answers gave it. */
function load(now: () => number, serverOffset: () => number | null) {
  const source = new Source();
  const store = new TranscriptStore({
    open: () => source,
    schedule: () => 1,
    cancel: vi.fn(),
    later: () => 0,
    stopLater: () => undefined,
    wait: () => 0,
    stopWaiting: () => undefined,
    now,
    serverOffset,
    hold: REPLAY_HOLD_MAX_MS,
  });
  store.connect(conversationId);
  const elapsed = (at: number) => {
    // What the page reads is the snapshot the store publishes; the hold's end publishes it.
    const { transcript } = store.getSnapshot();
    return runPresentation(transcript, at).elapsed;
  };
  return { source, elapsed };
}

// A slow model's page loaded again (found by a real case on 23 Dec 2026: "Thinking… · 3 s", a reload, "1 s"): the
// newest frame of a quiet run is as old as the silence, and its age was taken for a difference between the clocks.
describe("WEB-U-732 a run's time goes on over a reload", () => {
  it.each([
    ["the same as the reader's", 0],
    ["a minute ahead of the reader's", -60_000],
    ["a minute behind the reader's", 60_000],
  ])(
    "counts from the start when nothing comes after the replay, the server's clock %s",
    (_, skew) => {
      const at = stamp + skew + 90_000;
      const { source, elapsed } = load(
        () => at,
        () => skew,
      );
      for (const item of [ready, started, step, ready]) source.send(item);
      expect(elapsed(at)).toBe("1 min 30 s");
    },
  );

  it("takes the server's time when it is known only as the replay ends", () => {
    const at = stamp + 90_000;
    let offset: number | null = null;
    const { source, elapsed } = load(
      () => at,
      () => offset,
    );
    for (const item of [ready, started, step]) source.send(item);
    offset = 0;
    source.send(ready);
    expect(elapsed(at)).toBe("1 min 30 s");
  });

  it("still follows the sandbox's own clock from its first live frame (WEB-U-122)", () => {
    // The sandbox's clock is 40 s behind the server's, which is the reader's: the first live frame shows it.
    const skew = 40_000;
    let now = stamp + skew + 90_000;
    const { source, elapsed } = load(
      () => now,
      () => 0,
    );
    for (const item of [ready, started, step, ready]) source.send(item);
    now += 1_000;
    source.send({
      ...frame(3, { type: "reasoning.delta", text: "Let me see." }),
      ts: new Date(now - skew - 100).toISOString(),
    });
    expect(elapsed(now)).toBe("1 min 31 s");
  });

  it("doesn't take what a dropped line brings later for live", () => {
    // Loaded in a quiet stretch; the line drops, one step starts meanwhile, and the stream is back 40 s after it.
    let now = stamp + 90_000;
    const { source, elapsed } = load(
      () => now,
      () => 0,
    );
    for (const item of [ready, started, step, ready]) source.send(item);
    source.dispatchEvent(new Event("error"));
    now += 60_000;
    const missed = frame(3, { type: "step.started", step: 2, attempt: 1 }, 2);
    source.send(ready);
    source.send({ ...missed, ts: new Date(now - 40_000).toISOString() });
    source.send(ready);
    expect(elapsed(now)).toBe("2 min 30 s");
  });

  it("counts as before when no answer gave the server's time", () => {
    const at = stamp + 90_000;
    const { source, elapsed } = load(
      () => at,
      () => null,
    );
    for (const item of [ready, started, step, ready]) source.send(item);
    expect(elapsed(at)).toBe("0 s");
  });
});

// A reader's clock that was a minute behind is set right while the page is open: the smallest difference of the page's
// whole life would stay a minute wrong.
describe("WEB-U-734 the reader's clock is set right while a task is open", () => {
  /** An open task whose sandbox's clock is the server's; each live frame comes 100 ms after its stamp. */
  function open(server: { now: number }, behind: { by: number }) {
    const { source, elapsed } = load(
      () => server.now - behind.by,
      () => 0,
    );
    for (const item of [ready, started, step, ready]) source.send(item);
    let seq = 2;
    const live = (count: number) => {
      for (let i = 0; i < count; i++) {
        server.now += 100;
        source.send({
          ...frame(++seq, { type: "reasoning.delta", text: "Hm." }),
          ts: new Date(server.now - 100).toISOString(),
        });
      }
    };
    const reads = () => elapsed(server.now - behind.by);
    return { source, live, reads };
  }

  it("counts right again once twenty live events have come after it", () => {
    const server = { now: stamp + 60_000 };
    const behind = { by: 60_000 };
    const { live, reads } = open(server, behind);
    live(30);
    expect(reads()).toBe("1 min 3 s");
    behind.by = 0;
    live(20);
    expect(reads()).toBe("1 min 5 s");
  });

  it("doesn't forget the live events' difference for old events that come late", () => {
    const server = { now: stamp + 60_000 };
    const { source, live, reads } = open(server, { by: 0 });
    live(3);
    source.dispatchEvent(new Event("error"));
    const dropped = server.now;
    server.now += 90_000;
    source.send(ready);
    for (let i = 0; i < 25; i++)
      source.send({
        ...frame(6 + i, { type: "reasoning.delta", text: "Hm." }),
        ts: new Date(dropped + i).toISOString(),
      });
    source.send(ready);
    expect(reads()).toBe("2 min 30 s");
  });
});

describe("WEB-U-732 the server's time, from its ordinary answers", () => {
  const dated = (at: number) =>
    new Headers({
      "cache-control": "no-store",
      date: new Date(at).toUTCString(),
    });

  it("is the smallest difference seen: the header drops the second's part, and an answer takes its time", () => {
    const clock = createServerClock();
    expect(clock.offset()).toBeNull();
    const at = Date.UTC(2026, 11, 23, 12, 0, 0);
    clock.hear(dated(at), at + 950);
    clock.hear(dated(at + 1_000), at + 1_020);
    clock.hear(dated(at + 2_000), at + 2_700);
    expect(clock.offset()).toBe(20);
  });

  it("follows the reader's clock when it is set right: only the last twenty answers count (WEB-U-734)", () => {
    const clock = createServerClock();
    const at = Date.UTC(2026, 11, 23, 12, 0, 0);
    // A minute behind at first, then right.
    clock.hear(dated(at), at - 60_000 + 30);
    for (let i = 1; i < 20; i++) clock.hear(dated(at), at + 100 + i);
    expect(clock.offset()).toBe(-59_970);
    clock.hear(dated(at), at + 50);
    expect(clock.offset()).toBe(50);
  });

  it("isn't guessed from an answer without a time, or with one that can't be read", () => {
    const clock = createServerClock();
    clock.hear(new Headers(), 5);
    clock.hear(new Headers({ date: "soon" }), 5);
    expect(clock.offset()).toBeNull();
  });

  it("isn't taken from an answer that may have been kept: its time is when it was made", () => {
    const clock = createServerClock();
    const at = Date.UTC(2026, 11, 23, 12, 0, 0);
    const kept = new Headers({ date: new Date(at).toUTCString() });
    clock.hear(kept, at + 600_000);
    const aged = dated(at);
    aged.set("age", "600");
    clock.hear(aged, at + 600_000);
    expect(clock.offset()).toBeNull();
  });

  it("is heard on every answer, a refusal included", async () => {
    const heard = vi.fn();
    const at = Date.UTC(2026, 11, 23, 12, 0, 0);
    const client = new Transport({
      fetch: () =>
        Promise.resolve(
          new Response("{}", {
            status: 500,
            headers: {
              "content-type": "application/json",
              ...Object.fromEntries(dated(at)),
            },
          }),
        ),
      redirect: vi.fn(),
      currentPath: () => "/",
      sleep: () => Promise.resolve(),
      heard,
    });
    await expect(client.request("me", (value) => value)).rejects.toBeDefined();
    expect(heard).toHaveBeenCalledOnce();
    expect((heard.mock.calls[0]?.[0] as Headers).get("date")).toBe(
      new Date(at).toUTCString(),
    );
  });
});
