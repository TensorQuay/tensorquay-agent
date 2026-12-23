import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { act, fireEvent, render, screen } from "@testing-library/react";
import { Suspense, useState, type ComponentType } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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
      return Promise.reject(new Error("chunk failed"));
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

/**
 * Every part, and what the person sees where its code can't load:
 * "notice": it closes, a notice offers Try again, and the page stays; "in its place": the failure and Try again stand
 * where the part would; "panel" and "transcript": they stand in the files panel or in the transcript;
 * "page": they are all of the page; "nothing": the part draws nothing itself, and is asked for again (AskAgain).
 */
const PARTS: Record<
  string,
  "notice" | "in its place" | "nothing" | "page" | "panel" | "transcript"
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
  "shell/Shell.tsx NavigationDrawer": "notice",
  "transcript/ActivityLine.tsx LazyToolCard": "in its place",
  "transcript/DeferredMarkdown.tsx Markdown": "transcript",
  "transcript/LiveConversation.tsx ScreenLayer": "nothing",
  "transcript/TranscriptTurns.tsx BriefCard": "in its place",
  "transcript/TranscriptView.tsx LazyTurns": "transcript",
  "transcript/team-slot.tsx TeamLayer": "in its place",
};
/** Two stay away without a word, on purpose (the reason is beside each): the watchers' bar, and a message's files. */
const QUIET = [
  "transcript/LiveConversation.tsx WatchersBar",
  "transcript/TranscriptTurns.tsx SentAttachments",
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
        : shows === "in its place" || shows === "nothing"
          ? ["PanelBoundary"]
          : [],
    );
  });
});
