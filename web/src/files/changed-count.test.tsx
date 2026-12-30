import {
  focusManager,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { answered, unanswered } from "../api/reach";
import { Unreachable } from "../shell/Unreachable";
import { conversationId, runId, transcriptFrames } from "../test/frames";
import { apply, emptyTranscript } from "../transcript/reducer";
import { TranscriptView } from "../transcript/TranscriptView";
import type { ChangedFiles, Transcript } from "../transcript/types";

import { FilesPanel } from "./FilesPanel";
import { useChangedFiles, useReadChanges } from "./use-changed-files";

function Harness({ transcript }: { transcript: Transcript }) {
  const changed = useChangedFiles(conversationId, transcript);
  return (
    <TranscriptView
      transcript={transcript}
      changedFiles={changed}
      onReadChanges={useReadChanges(conversationId)}
    />
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
});

function show(answer: Response) {
  const fetch = vi.fn<typeof globalThis.fetch>(() => Promise.resolve(answer));
  vi.stubGlobal("fetch", fetch);
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(
    <QueryClientProvider client={cache}>
      <Harness transcript={transcriptFrames.reduce(apply, emptyTranscript())} />
    </QueryClientProvider>,
  );
  return fetch;
}
/** The transcript after one more run. */
const finish = (transcript: Transcript, run: string) =>
  (["run.started", "run.completed"] as const).reduce(
    (state, type) =>
      apply(state, {
        type: "event",
        seq: state.lastSeq + 1,
        run_id: run,
        step: null,
        ts: "2026-12-27T00:00:00.000Z",
        event: { type, run_id: run },
      }),
    transcript,
  );
const changedNone = () =>
  Response.json({
    run_id: runId,
    live: false,
    running: false,
    truncated: false,
    files: [],
  });
const change = (path: string) => ({
  path,
  status: "added",
  added: 1,
  removed: 0,
  binary: false,
  too_large: false,
});

// A page of a long task read its 20 newest runs' changes, and drew the whole transcript again at each answer that said
// they weren't recorded: 0.08 s more until it could be used than on 18.6.4 (found on 27 December 2026 by loading both).
describe("WEB-U-842 what a page can't say of a run's changes isn't drawn again", () => {
  const notRecorded = () =>
    Response.json(
      {
        error: {
          code: "changes_unavailable",
          message: "Not recorded.",
          retryable: false,
        },
      },
      { status: 404 },
    );
  /** Every object the hook handed on, one for each time the transcript is drawn. */
  function handed(answer: (run: string) => Response) {
    vi.stubGlobal(
      "fetch",
      // One after another, as a gateway answers them.
      vi.fn<typeof globalThis.fetch>(async (input) => {
        const run =
          /runs\/([^/]+)\/changes/.exec(
            input instanceof Request ? input.url : input.toString(),
          )?.[1] ?? "";
        const place = Number(run.slice(2)) - 9;
        await new Promise((resolve) => setTimeout(resolve, 5 * place));
        return answer(run);
      }),
    );
    const seen = new Set<ChangedFiles>();
    const transcript = Array.from({ length: 30 }, (_, n) => `r-${n}`).reduce(
      finish,
      emptyTranscript(),
    );
    function Probe() {
      seen.add(useChangedFiles(conversationId, transcript));
      return null;
    }
    render(
      <QueryClientProvider
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <Probe />
      </QueryClientProvider>,
    );
    return seen;
  }
  const settled = async (asked: number) => {
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(asked));
    await act(() => new Promise((resolve) => setTimeout(resolve, 200)));
  };

  it("20 answers that nothing was recorded change nothing", async () => {
    const seen = handed(notRecorded);
    await settled(20);
    expect(seen.size).toBe(1);
  });

  it("one that has files is told, once", async () => {
    const seen = handed((run) =>
      run === "r-29"
        ? Response.json({
            run_id: run,
            live: false,
            running: false,
            truncated: false,
            files: [change("report.md")],
          })
        : notRecorded(),
    );
    await settled(20);
    expect(seen.size).toBe(2);
    expect([...seen].at(-1)?.["r-29"]).toEqual(["report.md"]);
  });
});

// The turn summary counts the files the run changed, shell writes included, once they were recorded.
describe("WEB-U-024 files changed in the turn summary", () => {
  it("uses the run's recorded changes, which include files written by shell commands", async () => {
    const fetch = show(
      Response.json({
        run_id: runId,
        live: true,
        running: false,
        truncated: false,
        files: [change("report.md"), change("rows.txt")],
      }),
    );
    // The footer's own words: its details' copy for screen readers names the files too (WEB-U-461).
    expect(await screen.findByText(/^2 files changed$/)).toBeVisible();
    expect(fetch.mock.calls[0]?.[0]).toBe(
      `/api/v1/conversations/${conversationId}/runs/${runId}/changes?if_awake=true`,
    );
  });

  it("says nothing of files for a run without recorded changes: its commands may have written some (WEB-U-824)", async () => {
    show(
      Response.json(
        {
          error: {
            code: "changes_unavailable",
            message: "Not recorded.",
            retryable: false,
          },
        },
        { status: 404 },
      ),
    );
    await waitFor(() => expect(fetch).toHaveBeenCalled());
    await act(async () => {});
    expect(screen.queryByText(/files? changed/)).toBeNull();
    expect(screen.queryByText("What changed couldn't be read")).toBeNull();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });

  it("says nothing of files when it found none and didn't look at them all (WEB-U-824)", async () => {
    const fetch = show(
      Response.json({
        run_id: runId,
        live: true,
        running: false,
        truncated: true,
        files: [],
      }),
    );
    await waitFor(() => expect(fetch).toHaveBeenCalled());
    await act(async () => {});
    expect(screen.queryByText(/files? changed/)).toBeNull();
  });

  it("says nothing of files for runs older than those it asks for", () => {
    show(changedNone());
    let transcript = emptyTranscript();
    for (let run = 1; run <= 21; run += 1)
      transcript = finish(transcript, `run-${String(run)}`);
    const seen: ChangedFiles[] = [];
    function Read() {
      seen.push(useChangedFiles(conversationId, transcript));
      return null;
    }
    render(
      <QueryClientProvider client={new QueryClient()}>
        <Read />
      </QueryClientProvider>,
    );
    expect([seen[0]?.["run-1"], seen[0]?.["run-2"]]).toEqual([
      "unknown",
      "unknown",
    ]);
  });
});

// The hook is bounded - the gateway keeps 20 snapshots per workspace, and a closed run's answer
// never changes.
describe("WEB-U-024 the files-changed hook is bounded", () => {
  const runs = Array.from({ length: 50 }, (_, index) => `run-${index + 1}`);
  function manyRuns(): Transcript {
    let transcript = emptyTranscript();
    let seq = 0;
    for (const run of runs)
      for (const event of [
        { type: "run.started", run_id: run },
        { type: "run.completed", run_id: run },
      ] as const)
        transcript = apply(transcript, {
          type: "event",
          seq: ++seq,
          run_id: run,
          step: null,
          ts: new Date(Date.UTC(2026, 0, 1) + seq * 1000).toISOString(),
          event,
        });
    return transcript;
  }

  it("asks for at most the 20 latest runs, and a closed run only once", async () => {
    const fetch = vi.fn<typeof globalThis.fetch>((input) => {
      const run =
        /\/runs\/([^/]+)\/changes\?if_awake=true$/.exec(input as string)?.[1] ??
        "";
      return Promise.resolve(
        Response.json({
          run_id: run,
          live: false,
          running: false,
          truncated: false,
          files: [change("a.txt")],
        }),
      );
    });
    vi.stubGlobal("fetch", fetch);
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const transcript = manyRuns();
    const { rerender } = render(
      <QueryClientProvider client={cache}>
        <Harness transcript={transcript} />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(20));
    const asked = fetch.mock.calls.map(
      ([input]) =>
        /\/runs\/([^/]+)\/changes\?if_awake=true$/.exec(input as string)?.[1],
    );
    expect(asked.sort()).toEqual(runs.slice(-20).sort());
    // A closed answer is final: a new render or a window focus asks nothing again. Query notifications run at once
    // here (by default they wait a timer turn), so a refetch would start within this step: no waiting on a clock.
    notifyManager.setScheduler((callback) => callback());
    try {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
      rerender(
        <QueryClientProvider client={cache}>
          <Harness transcript={transcript} />
        </QueryClientProvider>,
      );
      await act(async () => {});
      expect(cache.isFetching()).toBe(0);
      expect(fetch).toHaveBeenCalledTimes(20);
    } finally {
      notifyManager.setScheduler((callback) => setTimeout(callback, 0));
    }
  });
});

/** The turn's page, with the changes' answers given in order; the last one repeats. */
function answers(...replies: (() => Response | Promise<Response>)[]) {
  let at = 0;
  const fetch = vi.fn<typeof globalThis.fetch>(() =>
    Promise.resolve(
      (replies[Math.min(at++, replies.length - 1)] as () => Response)(),
    ),
  );
  vi.stubGlobal("fetch", fetch);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(
    <QueryClientProvider client={client}>
      <Harness transcript={transcriptFrames.reduce(apply, emptyTranscript())} />
    </QueryClientProvider>,
  );
  return fetch;
}
const failure = () =>
  Response.json(
    { error: { code: "upstream_invalid", message: "No.", retryable: true } },
    { status: 502 },
  );
const changed = (...paths: string[]) =>
  Response.json({
    run_id: runId,
    live: true,
    running: false,
    truncated: false,
    files: paths.map(change),
  });
const NONE = /No files changed/;
const UNREAD = "What changed couldn't be read";

// Found on 27 December 2026: a run that wrote thousands of files, whose changes the gateway couldn't read, said "No
// files changed".
describe("WEB-U-824 a run whose changes can't be read never says how many files changed", () => {
  it("says so, and Try again reads them", async () => {
    let answer: (response: Response) => void = () => undefined;
    const later = () =>
      new Promise<Response>((resolve) => {
        answer = resolve;
      });
    const fetch = answers(failure, later, () => changed("a", "b", "c"));
    expect(await screen.findByText(UNREAD)).toBeVisible();
    expect(screen.queryByText(NONE)).toBeNull();
    expect(screen.queryByText(/\b\d+ files\b/)).toBeNull();
    // While it is asked again the line stays, and the button is busy, not gone.
    const again = screen.getByRole("button", { name: "Try again" });
    fireEvent.click(again);
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
    expect(again).toHaveAttribute("aria-busy", "true");
    expect(screen.getByText(UNREAD)).toBeVisible();
    act(() => answer(failure()));
    await waitFor(() => expect(again).not.toHaveAttribute("aria-busy"));
    expect(screen.getByText(UNREAD)).toBeVisible();
    fireEvent.click(again);
    expect(await screen.findByText(/^3 files changed$/)).toBeVisible();
    expect(screen.queryByText(UNREAD)).toBeNull();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });

  it("says no count while they are read for the first time", async () => {
    let answer: (response: Response) => void = () => undefined;
    answers(
      () =>
        new Promise<Response>((resolve) => {
          answer = resolve;
        }),
    );
    await waitFor(() => expect(fetch).toHaveBeenCalled());
    expect(screen.queryByText(NONE)).toBeNull();
    expect(screen.queryByText(UNREAD)).toBeNull();
    act(() => answer(changed()));
    // Read, and none: now it is true.
    expect(await screen.findByText(/^No files changed$/)).toBeVisible();
  });
});

/**
 * A task's page with its files panel and this many finished answers, whose changes the server can't read, but for the
 * runs named in `readable` or once it is healed.
 */
function manyUnread(count: number, readable: readonly string[] = []) {
  let well = false;
  /** What a run is answered with instead, once the test says so. */
  const refused = new Map<string, Response>();
  let silent = false;
  let [slow, reading, most] = [0, 0, 0];
  const asked: string[] = [];
  const fetch = vi.fn<typeof globalThis.fetch>((input) => {
    const run = /\/runs\/([^/]+)\/changes(?:\?if_awake=true)?$/.exec(
      input as string,
    )?.[1];
    if (run) asked.push(run);
    if (run && silent) return new Promise(() => undefined);
    if (run && slow) {
      reading += 1;
      most = Math.max(most, reading);
      return new Promise((settle) => {
        setTimeout(() => {
          reading -= 1;
          settle(readable.includes(run) ? changed("a", "b") : failure());
        }, slow);
      });
    }
    return Promise.resolve(
      refused.get(run ?? "")?.clone() ??
        (well || readable.includes(run ?? "") ? changed("a", "b") : failure()),
    );
  });
  vi.stubGlobal("fetch", fetch);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const page = (transcript: Transcript) => (
    <QueryClientProvider client={client}>
      <Unreachable />
      <Unread transcript={transcript} />
      <FilesPanel
        conversationId={conversationId}
        running={false}
        version={`${Object.keys(transcript.runs).at(-1) ?? ""}:${String(changes)}`}
        runs={[]}
        context={{ kind: "none" }}
        onClose={() => undefined}
      />
    </QueryClientProvider>
  );
  let changes = 0;
  let transcript = emptyTranscript();
  for (let run = 1; run <= count; run += 1)
    transcript = finish(transcript, `run-${String(run)}`);
  const { rerender } = render(page(transcript));
  return {
    asked: () => asked.length,
    /** From now on it takes the question and says nothing yet. */
    silence: () => {
      silent = true;
    },
    refuse: (run: string, answer: Response) => refused.set(run, answer),
    /** From now on each reading takes this long, and then fails; how many went on at once at most. */
    slowly: (ms: number) => {
      slow = ms;
    },
    atOnce: () => most,
    /** The run's state changes, so the panel reads again what it has. */
    runChanges: () => {
      changes += 1;
      rerender(page(transcript));
    },
    heal: () => {
      well = true;
    },
    newRun: () => {
      transcript = finish(transcript, "run-new");
      rerender(page(transcript));
    },
  };
}
/** What each answer's line is given, and Try again for the first of them. */
function Unread({ transcript }: { transcript: Transcript }) {
  const changes = Object.values(useChangedFiles(conversationId, transcript));
  const read = useReadChanges(conversationId);
  return (
    <>
      <p data-testid="unread">
        {changes.filter((files) => files === "unread").length}
      </p>
      <button onClick={() => void read("run-1")}>Read run 1</button>
    </>
  );
}
const unread = () => Number(screen.getByTestId("unread").textContent);
/** The clock is a test's own, but what asks again is loaded in real time: it is waited for before the clock goes on. */
const passes = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(0);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(ms);
  });
const MINUTE = 60_000;

// Found on 27 December 2026: a task with ten finished answers asked 88 times a minute, 785 times in 26 minutes.
describe("WEB-U-825 a task's changes that can't be read are asked for as one", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("ten finished answers wait together, ever longer, up to 4 minutes", async () => {
    const { asked, heal } = manyUnread(10);
    await passes(0);
    // Each once as the page opens; from then on one for all of them.
    expect(asked()).toBe(10);
    expect(unread()).toBe(10);
    await passes(MINUTE);
    expect(asked()).toBeLessThanOrEqual(10 + 6);
    await passes(25 * MINUTE);
    expect(asked()).toBeLessThanOrEqual(10 + 15);
    // Looking at another tab and back asks nothing: a person who does so often would ask for all of them each time.
    const before = asked();
    focusManager.setFocused(false);
    focusManager.setFocused(true);
    await passes(0);
    focusManager.setFocused(undefined);
    expect(asked()).toBe(before);
    // Once one can be read, all are asked for at once, each a single time.
    heal();
    await passes(4 * MINUTE);
    expect(unread()).toBe(0);
    expect(asked()).toBe(before + 10);
  });

  it("Try again and a new run's end read all of them at once", async () => {
    for (const way of ["Read run 1", "a new run"]) {
      const { asked, heal, newRun } = manyUnread(10);
      await passes(10 * MINUTE);
      heal();
      const before = asked();
      if (way === "a new run") newRun();
      else fireEvent.click(screen.getByRole("button", { name: way }));
      await passes(100);
      expect([way, unread()]).toEqual([way, 0]);
      expect(asked() - before).toBe(way === "a new run" ? 11 : 10);
      cleanup();
    }
  });

  it("a new run whose changes can't be read either adds one asking, not another row of them", async () => {
    const { asked, newRun } = manyUnread(10);
    await passes(10 * MINUTE);
    const before = asked();
    newRun();
    await passes(0);
    expect(asked()).toBe(before + 1);
    await passes(16 * MINUTE);
    expect(asked()).toBeLessThanOrEqual(before + 1 + 5);
  });

  it("one that can be read, read again and again, asks for none of the others", async () => {
    const { asked, runChanges } = manyUnread(10, ["run-10"]);
    await passes(0);
    expect(unread()).toBe(9);
    // The first that came asks once more for those that didn't.
    await passes(10 * MINUTE);
    const before = asked();
    for (let change = 0; change < 20; change += 1) {
      runChanges();
      await passes(0);
    }
    // Twenty times the one that is there, and not once the nine.
    expect(asked()).toBe(before + 20);
  });

  it("one that can't ever be read doesn't keep the others waiting", async () => {
    const readable: string[] = [];
    const { asked } = manyUnread(10, readable);
    await passes(0);
    readable.push("run-4");
    // Each has its turn.
    await passes(30 * MINUTE);
    expect(unread()).toBe(9);
    expect(asked()).toBeLessThanOrEqual(10 + 16 + 9 + 14);
  });

  it("while one is being asked for, none of the others is", async () => {
    const { asked, silence } = manyUnread(10);
    await passes(0);
    silence();
    const before = asked();
    await passes(10_000);
    expect(asked()).toBe(before + 1);
  });

  // WEB-U-867 (found by a reading on 28 Dec 2026): the run that was asked for them all was refused for good, and nobody
  // asked for the others any more.
  it.each([
    [404, "changes_unavailable"],
    [403, "forbidden"],
    [500, "internal"],
  ])(
    "one refused for good (%i %s) doesn't end the asking for the others",
    async (status, code) => {
      const readable: string[] = [];
      const { asked, refuse } = manyUnread(10, readable);
      await passes(0);
      // Whichever comes first: every one but the last is refused now.
      for (let run = 1; run < 10; run += 1)
        refuse(
          `run-${String(run)}`,
          Response.json(
            { error: { code, message: "x", retryable: false } },
            { status },
          ),
        );
      const before = asked();
      await passes(30 * MINUTE);
      // Each was asked for in its turn, none in one rush, and the last goes on being asked for.
      expect(asked() - before).toBeGreaterThan(9);
      expect(asked() - before).toBeLessThanOrEqual(9 + 16);
      readable.push("run-10");
      const last = asked();
      await passes(4 * MINUTE);
      expect(asked()).toBe(last + 1);
    },
  );
});

// WEB-U-875 (asked by a review on 28 Dec 2026): each reading asks the task's one environment for every file.
describe("WEB-U-875 a task's changes are asked for again one run at a time", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("while one is still being read, the server's return asks for no other beside it", async () => {
    const { asked, slowly, atOnce } = manyUnread(10);
    await passes(0);
    slowly(20_000);
    const before = asked();
    // Every 3 s the network is cut and comes back, as another request's answer tells.
    for (let turn = 0; turn < 200; turn += 1) {
      unanswered();
      answered();
      await passes(3_000);
    }
    expect(asked() - before).toBeGreaterThan(3);
    expect(atOnce()).toBe(1);
  });

  it("one that is there, read again by the page, holds the others up only until it has come", async () => {
    const { asked, slowly, atOnce, runChanges } = manyUnread(10, ["run-1"]);
    await passes(0);
    slowly(20_000);
    runChanges();
    await passes(0);
    const before = asked();
    await passes(19_000);
    expect(asked()).toBe(before);
    await passes(5 * MINUTE);
    expect(asked()).toBeGreaterThan(before);
    expect(atOnce()).toBe(1);
  });
});
