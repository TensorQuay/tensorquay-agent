import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { act, fireEvent, render, screen } from "@testing-library/react";
import { Suspense, useState, type ComponentType } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import { codeFileGone } from "../api/code-file";

import { OpenedBoundary, PanelBoundary } from "./PanelBoundary";
import { part } from "./part";
import { Toast } from "./Toast";
import { toastStore } from "./toast-store";

const FAILED = "This panel could not be displayed.";
const Report = ({ name = "Report" }: { name?: string }) => <p>{name}</p>;

/** A part whose code fails to arrive `times` times, then comes; `load` counts how often it was asked for. */
function failing(times: number) {
  let left = times;
  const load = vi.fn((): Promise<ComponentType<{ name?: string }>> => {
    if (left > 0) {
      left -= 1;
      return Promise.reject(
        // As the bundler words it.
        new Error(
          "Failed to load chunk /_next/static/chunks/part.js from module 1",
        ),
      );
    }
    return Promise.resolve(Report);
  });
  return { load, Part: part(load) };
}
/** Lets loads settle and React draw what came of them. */
const settle = () =>
  act(() => new Promise<void>((resolve) => setTimeout(resolve, 20)));

beforeEach(() => {
  // React reports the caught error; the boundary is what is under test.
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});
afterEach(() => {
  act(() => {
    for (const { id } of toastStore.snapshot()) toastStore.dismiss(id);
  });
  vi.restoreAllMocks();
});

// Found on 16 Dec 2026 on a slow line, older than 18.5.0: React's lazy keeps a failed load for good, so Try again
// showed the same failure however often it was pressed.
describe("WEB-U-618 a part whose code couldn't load is asked for again", () => {
  it("asks once for each try, says so again while it fails, and shows the part when its code comes", async () => {
    const { load, Part } = failing(2);
    render(
      <PanelBoundary>
        <Suspense fallback={<p>Loading</p>}>
          <Part />
        </Suspense>
      </PanelBoundary>,
    );
    await settle();
    expect(screen.getByRole("alert")).toHaveTextContent(FAILED);
    expect(load).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
    expect(screen.getByRole("alert")).toHaveTextContent(FAILED);
    expect(load).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
    expect(screen.getByText("Report")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(load).toHaveBeenCalledTimes(3);
  });

  it("closes what a press opened, leaves the page, and opens it on Try again or at its own button", async () => {
    const { load, Part } = failing(2);
    function Page() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <input aria-label="Message" defaultValue="Not sent yet" />
          <button onClick={() => setOpen(true)}>Open</button>
          {open && (
            <OpenedBoundary
              onClose={() => setOpen(false)}
              onRetry={() => setOpen(true)}
            >
              <Suspense fallback={null}>
                <Part />
              </Suspense>
            </OpenedBoundary>
          )}
          <Toast />
        </>
      );
    }
    render(<Page />);
    const open = screen.getByRole("button", { name: "Open" });
    fireEvent.click(open);
    await settle();
    expect(screen.getByRole("status")).toHaveTextContent(FAILED);
    expect(screen.getByLabelText("Message")).toHaveValue("Not sent yet");
    // The notice's Try again: it goes with the press, and one that fails leaves one notice, not two.
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
    expect(screen.getAllByRole("status")).toHaveLength(1);
    expect(load).toHaveBeenCalledTimes(2);
    fireEvent.click(open);
    await settle();
    expect(screen.getByText("Report")).toBeVisible();
    expect(load).toHaveBeenCalledTimes(3);
    expect(screen.getByLabelText("Message")).toHaveValue("Not sent yet");
  });

  it("loads a part that came only once, and keeps one that shows while another is tried again", async () => {
    const good = failing(0);
    const bad = failing(1);
    const later = failing(1);
    const page = (more: boolean) => (
      <Suspense fallback={null}>
        <good.Part name="Kept" />
        <PanelBoundary>
          <bad.Part name="Came back" />
        </PanelBoundary>
        <PanelBoundary>{more && <later.Part name="Later" />}</PanelBoundary>
      </Suspense>
    );
    const { rerender } = render(page(false));
    await settle();
    const kept = screen.getByText("Kept");
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
    const back = screen.getByText("Came back");
    // A third one fails later: what came back stays as it is, with what the person did in it.
    rerender(page(true));
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
    rerender(page(true));
    expect(screen.getByText("Later")).toBeVisible();
    expect(screen.getByText("Came back")).toBe(back);
    expect(bad.load).toHaveBeenCalledTimes(2);
    expect(screen.getByText("Kept")).toBe(kept);
    expect(good.load).toHaveBeenCalledTimes(1);
  });
});

// WEB-U-744 (18.6.1): a page left open over an upgrade asks for code files the new version no longer has, so Try again
// could never help. Once the server says that the file is gone, the page offers its reload instead, after the first failure
// already (28 Dec 2026). A line that dropped for a moment is no upgrade: the file is there, or nothing answers, and Try again stays.
describe("WEB-U-744 a part whose code is gone offers the page's reload", () => {
  const reload = vi.fn();
  const panel = (Part: ComponentType<{ name?: string }>) =>
    render(
      <PanelBoundary>
        <Suspense fallback={<p>Loading</p>}>
          <Part />
        </Suspense>
      </PanelBoundary>,
    );
  const again = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
  };
  beforeEach(() => {
    reload.mockClear();
    vi.stubGlobal("location", { ...window.location, reload });
    vi.spyOn(api, "me").mockRejectedValue(new ApiError(401, "x", "x"));
  });
  /** What the server says of the file that didn't load; "nothing": it doesn't answer. */
  const file = (status: number | "nothing") => {
    const asked = vi.fn<(url: string) => Promise<Response>>(() =>
      status === "nothing"
        ? Promise.reject(new TypeError("Failed to fetch"))
        : Promise.resolve(new Response(null, { status })),
    );
    vi.stubGlobal("fetch", asked);
    return asked;
  };
  afterEach(() => vi.unstubAllGlobals());

  it("offers it after the first failure, in the button's place", async () => {
    const asked = file(404);
    const { Part } = failing(9);
    panel(Part);
    await settle();
    expect(asked.mock.calls.map(([url]) => url)).toEqual([
      "/_next/static/chunks/part.js",
    ]);
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Reload the page" }));
    expect(reload).toHaveBeenCalledOnce();
  });

  it.each([
    ["the file is there, as after a line that dropped", 200],
    ["nothing answers", "nothing"],
    ["the server has trouble of its own", 502],
  ] as const)("keeps Try again while %s", async (_, answer) => {
    file(answer);
    const { Part } = failing(2);
    panel(Part);
    await settle();
    await again();
    expect(screen.queryByRole("button", { name: /Reload/ })).toBeNull();
    await again();
    expect(screen.getByText("Report")).toBeVisible();
  });

  // Browsers and bundlers put the file's address in brackets, in quotes or before a full stop.
  it.each([
    "Loading chunk 123 failed.\n(error: https://example.org/_next/static/chunks/123.js)",
    "Failed to load chunk '/_next/static/chunks/123.js' from module 1",
    'Importing "https://example.org/_next/static/chunks/123.js" failed',
    "Failed to fetch /_next/static/chunks/123.js.",
    "Failed to fetch /_next/static/chunks/123.js?dpl=7, twice",
  ])(
    "asks for the file itself, whatever stands around its name: %s",
    async (message) => {
      const asked = file(200);
      expect(await codeFileGone(new Error(message))).toBe(false);
      expect(asked.mock.calls.map(([url]) => url)).toEqual([
        "/_next/static/chunks/123.js",
      ]);
    },
  );

  it("asks nothing for a message that names no file", async () => {
    const asked = file(404);
    expect(
      await codeFileGone(new Error("Failed to load /_next/static/chunks/")),
    ).toBe(false);
    expect(asked).not.toHaveBeenCalled();
  });

  it("offers it in the notice of what a press opened", async () => {
    file(404);
    const { Part } = failing(9);
    function Page() {
      const [open, setOpen] = useState(true);
      return (
        <>
          {open && (
            <OpenedBoundary
              onClose={() => setOpen(false)}
              onRetry={() => setOpen(true)}
            >
              <Suspense fallback={null}>
                <Part />
              </Suspense>
            </OpenedBoundary>
          )}
          <Toast />
        </>
      );
    }
    render(<Page />);
    await settle();
    expect(screen.getAllByRole("status")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Reload the page" }));
    expect(reload).toHaveBeenCalledOnce();
  });

  it("asks nothing when a part fails as it draws: its code is there", async () => {
    const asked = file(404);
    panel(() => {
      throw new Error("Can't draw /_next/static/chunks/part.js");
    });
    await settle();
    expect(asked).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  });

  it("takes no answer within 3 seconds for a line that is slow, so a notice never waits for it", async () => {
    vi.useFakeTimers();
    try {
      vi.stubGlobal("fetch", () => new Promise(() => undefined));
      const gone = codeFileGone(
        new Error("Failed to load chunk /_next/static/chunks/part.js"),
      );
      await vi.advanceTimersByTimeAsync(3_000);
      await expect(gone).resolves.toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

/**
 * Every part, and what the person sees where its code can't load:
 * "notice": it closes, a notice offers Try again, and the page stays; "in its place": the failure and Try again stand
 * where the part would; "panel" and "transcript": they stand in the files panel or in the transcript;
 * "page": they are all of the page; "nothing": the part draws nothing itself, and is asked for again (AskAgain);
 * "the usual words": what every such place says without it.
 */
const PARTS: Record<
  string,
  | "notice"
  | "in its place"
  | "nothing"
  | "page"
  | "panel"
  | "transcript"
  | "the usual words"
> = {
  "app/providers.tsx NotFoundPage": "in its place",
  "auth/AccountMenu.tsx AccountActions": "in its place",
  "conversations/ConversationControls.tsx DeleteFromHeader": "notice",
  "conversations/ConversationList.tsx DeleteConversation": "notice",
  "conversations/ConversationList.tsx SidebarHelpers": "in its place",
  "conversations/ConversationPage.tsx PrivateTask": "page",
  "conversations/TaskChoices.tsx EnvironmentChange": "notice",
  "conversations/TaskChoices.tsx LevelBack": "notice",
  "conversations/TaskSearch.tsx TaskSearchResults": "in its place",
  "conversations/TaskSearchHost.tsx TaskSearch": "notice",
  "files/FilesPanel.tsx ChangesView": "panel",
  "files/FilesPanel.tsx ContextView": "panel",
  "files/FilesPanel.tsx FilePreview": "panel",
  "files/FilesPanel.tsx ScreenPanel": "panel",
  "files/LazyFilesPanel.tsx Panel": "in its place",
  "left-out/going-back.tsx GoBackDialog": "notice",
  "shell/Shell.tsx NavigationDrawer": "notice",
  "transcript/ActivityLine.tsx LazyToolCard": "in its place",
  "transcript/DeferredMarkdown.tsx Markdown": "transcript",
  "transcript/LiveConversation.tsx ScreenLayer": "nothing",
  "transcript/TranscriptTurns.tsx BriefCard": "in its place",
  "transcript/TranscriptTurns.tsx BringBack": "in its place",
  "transcript/TranscriptTurns.tsx RefusedNext": "the usual words",
  "transcript/TranscriptTurns.tsx TryAgain": "in its place",
  "transcript/TranscriptView.tsx LazyTurns": "transcript",
  "transcript/team-slot.tsx TeamLayer": "in its place",
};
/**
 * Six stay away without a word, on purpose (the reason is beside each): the files an answer names, the line about a
 * sound file, the watchers' bar, a message's files, the line of a model that took over, and what an administrator checks
 * of a refused model.
 */
const QUIET = [
  "transcript/AssistantMarkdown.tsx ShownFiles",
  "transcript/Composer.tsx SoundLine",
  "transcript/LiveConversation.tsx WatchersBar",
  // The refusal's own words stand there, without the way to the model (WEB-U-877).
  "transcript/RefusedModel.tsx Loaded",
  "transcript/TranscriptTurns.tsx SentAttachments",
  // Its own words stand there when its code can't load: the names the run recorded (WEB-U-844).
  "transcript/TranscriptTurns.tsx SwitchedModel",
];

const SRC = join(process.cwd(), "src");
const sources = readdirSync(SRC, { recursive: true, encoding: "utf8" })
  .filter((file) => file.endsWith(".tsx") && !file.includes(".test."))
  .map((file) => ({ file, text: readFileSync(join(SRC, file), "utf8") }));
const declared = (how: string) =>
  sources
    .flatMap(({ file, text }) =>
      [...text.matchAll(new RegExp(`const (\\w+) = ${how}\\(`, "g"))].map(
        ([, name]) => `${file} ${name ?? ""}`,
      ),
    )
    .sort();

describe("WEB-U-618 every part that loads later", () => {
  it("goes through the one helper, and says what shows when its code can't load", () => {
    expect(declared("part")).toEqual(Object.keys(PARTS).sort());
    expect(declared("lazy")).toEqual(QUIET);
  });

  it.each(Object.entries(PARTS))("%s: %s", (key, shows) => {
    const [file = "", name = ""] = key.split(" ");
    const text = sources.find((one) => one.file === file)?.text ?? "";
    // The innermost boundary around where it is drawn, in its own file.
    const before = text.slice(0, text.search(new RegExp(`<${name}\\b`)));
    const open = ["OpenedBoundary", "PanelBoundary"].filter(
      (tag) =>
        before.split(new RegExp(`<${tag}\\b`)).length >
        before.split(`</${tag}>`).length,
    );
    expect(open).toEqual(
      shows === "notice"
        ? ["OpenedBoundary"]
        : ["in its place", "nothing", "the usual words"].includes(shows)
          ? ["PanelBoundary"]
          : [],
    );
  });
});
