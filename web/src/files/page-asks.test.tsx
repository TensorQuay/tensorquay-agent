import {
  focusManager,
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

import { ApiError } from "../api/error";
import { conversationId, runId, transcriptFrames } from "../test/frames";
import { settleLazy } from "../test/lazy";
import { apply, emptyTranscript } from "../transcript/reducer";
import { TranscriptView } from "../transcript/TranscriptView";

import { FilesPanel } from "./FilesPanel";
import { isResting, pressFor, readFor, wasResting } from "./page-asks";
import { SheetPreview } from "./SheetPreview";
import { useChangedFiles, useReadChanges } from "./use-changed-files";

// WEB-U-826, WEB-U-827 (GW-I-660): on a microVM a question about a task's files can start its sandbox. The gateway here is one
// whose sandbox rests: it answers the page's own questions with "sandbox_not_ready", and starts it for a person's.

let awake = false;
/** An older gateway doesn't know the word: it refuses the request as a whole, in plain text. */
let older = false;
let asked: string[] = [];
/** The next answers of a task whose sandbox is there, by the request's last part. */
let failing: number | null = null;
/** Set: a person's read is answered once this is, as a sandbox takes a moment to start. */
let starting: Promise<void> | null = null;
const refused = (status: number, code: string) =>
  Response.json(
    { error: { code, message: "Refused.", retryable: false } },
    { status },
  );

beforeEach(() => {
  awake = false;
  older = false;
  asked = [];
  failing = null;
  starting = null;
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input) => {
      const url = new URL(input as string, "http://localhost");
      const quiet = url.searchParams.get("if_awake") === "true";
      const what = /\/(changes|diff|content|files)$/.exec(url.pathname)?.[1];
      asked.push(`${what ?? url.pathname}${quiet ? " if awake" : ""}`);
      if (older && quiet && what !== "changes")
        return new Response("unknown field", { status: 400 });
      if (quiet && !awake && !older) return refused(409, "sandbox_not_ready");
      if (starting) await starting;
      awake = true;
      if (failing !== null) return refused(failing, "internal");
      return Response.json(
        what === "changes"
          ? {
              run_id: runId,
              live: true,
              running: false,
              truncated: false,
              files: ["a.txt", "b.txt", "c.txt"].map((path) => ({
                path,
                status: "modified",
                added: 1,
                removed: 0,
                binary: false,
                too_large: false,
              })),
            }
          : {
              path: "",
              items: [
                {
                  name: "notes.txt",
                  kind: "file",
                  size: 3,
                  modified_at: "2026-01-01T00:00:00Z",
                },
              ],
              next_after: null,
            },
      );
    }),
  );
});
afterEach(() => {
  cleanup();
  focusManager.setFocused(undefined);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const client = () =>
  new QueryClient({ defaultOptions: { queries: { retry: false } } });
/** The person comes back to the tab. */
const back = async () => {
  await act(async () => {
    focusManager.setFocused(false);
    focusManager.setFocused(true);
    await new Promise((done) => setTimeout(done, 20));
  });
};

function Turn() {
  const transcript = transcriptFrames.reduce(apply, emptyTranscript());
  return (
    <TranscriptView
      transcript={transcript}
      changedFiles={useChangedFiles(conversationId, transcript)}
      onReadChanges={useReadChanges(conversationId)}
    />
  );
}
const panel = (restored: boolean) => (
  <FilesPanel
    conversationId={conversationId}
    running={false}
    version="1"
    restored={restored}
    runs={[{ id: runId, label: "Run 1", startedAt: null }]}
    onClose={() => undefined}
  />
);
const show = (ui: React.ReactNode) =>
  render(<QueryClientProvider client={client()}>{ui}</QueryClientProvider>);

describe("WEB-U-826 a turn's changes are read by a press where the page may not ask by itself", () => {
  it("offers them, says neither a number nor a failure, and one press reads them", async () => {
    show(<Turn />);
    const press = await screen.findByRole("button", {
      name: "Press to see which files changed",
    });
    expect(screen.queryByText(/^(\d+|No) files? changed$/)).toBeNull();
    expect(screen.queryByText("What changed couldn't be read")).toBeNull();
    await back();
    expect(new Set(asked)).toEqual(new Set(["changes if awake"]));
    asked = [];
    let started = () => {};
    starting = new Promise((done) => (started = done));
    fireEvent.click(press);
    await waitFor(() => expect(asked).toEqual(["changes"]));
    await act(async () => {});
    // Busy while the sandbox starts, and still the same offer: no word of a failure in between.
    expect(screen.queryByText("What changed couldn't be read")).toBeNull();
    expect(screen.getByRole("button", { name: /Press to see/ })).toBeVisible();
    started();
    expect(await screen.findByText(/^3 files changed$/)).toBeVisible();
    expect(asked).toEqual(["changes"]);
    expect(screen.queryByRole("button", { name: /Press to see/ })).toBeNull();
  });

  it("what is there stays when the task goes to rest, however often the person comes back", async () => {
    awake = true;
    vi.useFakeTimers({ shouldAdvanceTime: true });
    show(<Turn />);
    expect(await screen.findByText(/^3 files changed$/)).toBeVisible();
    awake = false;
    for (let time = 0; time < 3; time += 1) {
      vi.setSystemTime(Date.now() + 60_000);
      await back();
      expect(screen.getByText(/^3 files changed$/)).toBeVisible();
    }
    expect(asked.length).toBeGreaterThan(1);
    expect(new Set(asked)).toEqual(new Set(["changes if awake"]));
    expect(awake).toBe(false);
  });

  it("another press that woke the task shows them too, and they start nothing themselves", async () => {
    const cache = client();
    const view = (more: React.ReactNode) => (
      <QueryClientProvider client={cache}>
        <Turn />
        {more}
      </QueryClientProvider>
    );
    const { rerender } = render(view(null));
    await screen.findByRole("button", { name: /Press to see/ });
    asked = [];
    // The person opens the Files panel, and its list starts the sandbox.
    rerender(view(panel(false)));
    expect(await screen.findByText("notes.txt")).toBeVisible();
    expect(await screen.findByText(/^3 files changed$/)).toBeVisible();
    expect(screen.queryByRole("button", { name: /Press to see/ })).toBeNull();
    expect(asked).toEqual(["files", "changes if awake"]);
  });

  it("a press whose read fails says so, with Try again", async () => {
    show(<Turn />);
    failing = 500;
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Press to see which files changed",
      }),
    );
    expect(
      await screen.findByText("What changed couldn't be read"),
    ).toBeVisible();
    failing = null;
    awake = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/^3 files changed$/)).toBeVisible();
  });
});

describe("WEB-U-827 the Files panel starts a sandbox for a person only", () => {
  it("left open and loaded again, it shows the files on a press", async () => {
    show(panel(true));
    expect(
      await screen.findByText(
        "This task is sleeping. Its files show when you ask for them.",
      ),
    ).toBeVisible();
    await back();
    expect(new Set(asked)).toEqual(new Set(["files if awake"]));
    fireEvent.click(screen.getByRole("button", { name: "Show the files" }));
    expect(
      await screen.findByRole("button", { name: /notes\.txt/ }),
    ).toBeVisible();
    expect(asked.at(-1)).toBe("files");
  });

  it("opened by a press, it reads at once; later reads are the page's, and the list stays", async () => {
    show(panel(false));
    const file = await screen.findByRole("button", { name: /notes\.txt/ });
    expect(asked).toContain("files");
    awake = false;
    asked = [];
    await back();
    await back();
    expect(new Set(asked)).toEqual(new Set(["files if awake"]));
    expect(file).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Refresh files" }));
    await waitFor(() => expect(asked.at(-1)).toBe("files"));
  });

  it("the Changes tab is a person's to open, also in a panel that came with the page", async () => {
    show(panel(true));
    await screen.findByRole("button", { name: "Show the files" });
    fireEvent.click(screen.getByRole("tab", { name: "Changes" }));
    await settleLazy();
    expect(await screen.findByText("a.txt")).toBeVisible();
    expect(asked).toContain("changes");
    awake = false;
    asked = [];
    await back();
    expect(new Set(asked)).toEqual(new Set(["changes if awake"]));
    expect(screen.getByText("a.txt")).toBeVisible();
    // Back to the files: a person's going, so no second press.
    fireEvent.click(screen.getByRole("tab", { name: "Files" }));
    expect(
      await screen.findByRole("button", { name: /notes\.txt/ }),
    ).toBeVisible();
  });

  it("a gateway from before 18.7.0, which refuses the word, is asked as it was then", async () => {
    older = true;
    show(panel(true));
    expect(
      await screen.findByRole("button", { name: /notes\.txt/ }),
    ).toBeVisible();
    expect(asked.slice(0, 2)).toEqual(["files if awake", "files"]);
  });
});

describe("WEB-U-827 one press starts one read", () => {
  const key = ["files", "task", "folder"];
  const signal = () => new AbortController().signal;
  const no = (status: number, code: string) =>
    new ApiError(status, code, "Refused.");

  it("the next read is the page's again, and so is a press nobody took in time", async () => {
    vi.useFakeTimers();
    const words: boolean[] = [];
    const ask = (ifAwake: boolean) => {
      words.push(ifAwake);
      return Promise.resolve(1);
    };
    pressFor(key);
    await readFor(key, signal(), ask);
    await readFor(key, signal(), ask);
    pressFor(key);
    vi.advanceTimersByTime(5_001);
    await readFor(key, signal(), ask);
    expect(words).toEqual([false, true, true]);
  });

  it("stays the person's while every place is taken, and when another read overtakes it", async () => {
    vi.useFakeTimers();
    const words: boolean[] = [];
    const answers = [no(429, "busy"), no(0, "network"), null];
    const cut = new AbortController();
    const ask = (ifAwake: boolean) => {
      words.push(ifAwake);
      const error = answers.shift();
      if (error?.code === "network") cut.abort();
      return error ? Promise.reject(error) : Promise.resolve(1);
    };
    pressFor(key);
    await expect(readFor(key, signal(), ask)).rejects.toThrow();
    vi.advanceTimersByTime(10_000);
    await expect(readFor(key, cut.signal, ask)).rejects.toThrow();
    await readFor(key, signal(), ask);
    expect(words).toEqual([false, false, false]);
  });

  it("a press during the page's own question is answered; a refusal of the path is not asked twice", async () => {
    const words: boolean[] = [];
    const pressing = (ifAwake: boolean) => {
      words.push(ifAwake);
      if (!ifAwake) return Promise.resolve(1);
      pressFor(key);
      return Promise.reject(no(409, "sandbox_not_ready"));
    };
    expect(await readFor(key, signal(), pressing)).toBe(1);
    expect(words).toEqual([true, false]);
    const path = vi.fn(() => Promise.reject(no(400, "path_invalid")));
    await expect(readFor(key, signal(), path)).rejects.toThrow();
    expect(path).toHaveBeenCalledTimes(1);
  });

  it("says that it rests, until a read tells otherwise", async () => {
    const rest = () => Promise.reject(no(409, "sandbox_not_ready"));
    const error: unknown = await readFor(key, signal(), rest).catch(
      (caught: unknown) => caught,
    );
    expect([isResting(error), wasResting(key)]).toEqual([true, true]);
    await readFor(key, signal(), () => Promise.resolve(1));
    expect(wasResting(key)).toBe(false);
  });
});

describe("WEB-U-827 a spreadsheet that changed is read by the page itself", () => {
  it("a new version starts nothing and offers a press; opening one and choosing a sheet are a person's", async () => {
    const sheets: string[] = [];
    let resting = false;
    vi.mocked(fetch).mockImplementation((input) => {
      const url = new URL(input as string, "http://localhost");
      const quiet = url.searchParams.get("if_awake") === "true";
      const sheet = url.searchParams.get("sheet") ?? "Sales";
      sheets.push(`${sheet}${quiet ? " if awake" : ""}`);
      if (quiet && resting)
        return Promise.resolve(refused(409, "sandbox_not_ready"));
      return Promise.resolve(
        Response.json({
          sheets: ["Sales", "Costs"],
          sheet,
          rows: [[`${sheet} table`]],
          total_rows: 1,
          truncated_cells: 0,
          more_rows: false,
          more_columns: false,
          unsaved_formulas: 0,
          charts: false,
        }),
      );
    });
    const cache = client();
    const view = (etag: string) => (
      <QueryClientProvider client={cache}>
        <SheetPreview
          conversationId={conversationId}
          path="budget.xlsx"
          name="budget.xlsx"
          size={10}
          etag={etag}
          limit={100}
        />
      </QueryClientProvider>
    );
    const { rerender } = render(view("e1"));
    expect(await screen.findByText("Sales table")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Costs" }));
    expect(await screen.findByText("Costs table")).toBeVisible();
    expect(sheets).toEqual(["Sales", "Costs"]);

    resting = true;
    rerender(view("e2"));
    fireEvent.click(
      await screen.findByRole("button", { name: "Show the files" }),
    );
    expect(await screen.findByText("Costs table")).toBeVisible();
    expect(sheets).toEqual(["Sales", "Costs", "Costs if awake", "Costs"]);
  });
});
