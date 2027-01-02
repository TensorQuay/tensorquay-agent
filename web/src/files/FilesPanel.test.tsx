import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { FileEntry, User } from "../protocol/generated/api";
import { contextLoaded } from "../test/context";
import { conversationId } from "../test/frames";
import { settleLazy } from "../test/lazy";
import { LIMITS } from "../test/user";
import { emptyTranscript } from "../transcript/reducer";

import { FilesPanel } from "./FilesPanel";

const modified_at = "2026-01-01T00:00:00Z";
const entry = (
  name: string,
  kind: FileEntry["kind"] = "file",
  size = 12,
): FileEntry => ({ name, kind, size, modified_at });
type Answer = {
  status?: number;
  body: unknown;
  headers?: Record<string, string>;
};
let folders: Record<string, Answer[]> = {};
let contents: Record<string, Answer> = {};
const fetch = vi.fn<typeof globalThis.fetch>();
const refusal = (status: number, code: string): Answer => ({
  status,
  body: { error: { code, message: "Refused.", retryable: false } },
});
const page = (
  path: string,
  items: FileEntry[],
  next_after: string | null = null,
): Answer => ({ body: { path, items, next_after } });
const text = (path: string, value: string | null, extra = {}): Answer => ({
  body: {
    path,
    size: value?.length ?? 4096,
    modified_at,
    etag: '"1-2-3"',
    binary: value === null,
    truncated: false,
    text: value,
    ...extra,
  },
});

beforeEach(() => {
  folders = {
    "": [
      page("", [
        entry("src", "dir", 0),
        entry("README.md"),
        entry("latest", "link"),
      ]),
    ],
    src: [page("src", [entry("app.py")])],
  };
  contents = {};
  fetch.mockReset().mockImplementation((input) => {
    const url = new URL(input as string, "http://localhost");
    const path = url.searchParams.get("path") ?? "";
    const answer = url.pathname.endsWith("/files/content")
      ? contents[path]
      : folders[path]?.shift();
    return Promise.resolve(
      Response.json(answer?.body ?? refusal(404, "not_found").body, {
        status: answer ? (answer.status ?? 200) : 404,
        ...(answer?.headers ? { headers: answer.headers } : {}),
      }),
    );
  });
  vi.stubGlobal("fetch", fetch);
});
afterEach(() => {
  vi.unstubAllGlobals();
});

function wrapper(role?: User["role"]) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  // The page loaded the session before the panel; the panel only reads it.
  if (role)
    cache.setQueryData<User>(["session"], {
      id: "user-1",
      email: "person@example.com",
      role,
      internet: "none",
      limits: LIMITS,
      features: { agent_teams: false },
    });
  return function Providers({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={cache}>{children}</QueryClientProvider>;
  };
}
function show(
  props: Partial<Parameters<typeof FilesPanel>[0]> = {},
  role?: User["role"],
) {
  const onClose = vi.fn();
  const view = render(
    <FilesPanel
      conversationId={conversationId}
      running={false}
      version="idle"
      runs={[]}
      context={{ kind: "none" }}
      onClose={onClose}
      {...props}
    />,
    { wrapper: wrapper(role) },
  );
  return { ...view, onClose };
}
const listed = async () =>
  within(await screen.findByRole("list", { name: /^Files in/ }))
    .getAllByRole("listitem")
    .map((item) => item.textContent);

describe("WEB-U-022 files panel", () => {
  // The body scrolls, and in the panel floating below 1280 px it often must: the keyboard reaches it (WCAG 2.1.1;
  // axe scrollable-region-focusable), as the tabs pattern gives a tab panel.
  it("lets the keyboard reach and scroll the panel's body", () => {
    show();
    expect(screen.getByRole("tabpanel")).toHaveAttribute("tabindex", "0");
  });

  // .git and other dotfiles were listed first, which is noise. They wait behind one quiet button.
  it("hides dotfiles until asked, and says how many", async () => {
    folders[""] = [
      page("", [entry(".git", "dir", 0), entry(".env"), entry("README.md")]),
    ];
    show();
    expect(await listed()).toEqual(["README.md12 B"]);
    fireEvent.click(
      screen.getByRole("button", { name: "Show hidden files (2)" }),
    );
    expect(await listed()).toEqual([".git", ".env12 B", "README.md12 B"]);
    fireEvent.click(screen.getByRole("button", { name: "Hide hidden files" }));
    expect(await listed()).toEqual(["README.md12 B"]);
  });

  it("lists a folder, opens a subfolder and returns through the path", async () => {
    show();
    expect(await listed()).toEqual([
      "src",
      "README.md12 B",
      "latestLink, not followed",
    ]);
    expect(screen.queryByRole("button", { name: /latest/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "src" }));
    await waitFor(async () => expect(await listed()).toEqual(["app.py12 B"]));
    const path = screen.getByRole("navigation", { name: "Folder path" });
    expect(within(path).getByText("src")).toHaveAttribute(
      "aria-current",
      "page",
    );
    folders[""] = [page("", [entry("README.md")])];
    fireEvent.click(within(path).getByRole("button", { name: "Workspace" }));
    await waitFor(async () =>
      expect(await listed()).toEqual(["README.md12 B"]),
    );
  });

  it("previews text with a download link and returns to the folder", async () => {
    contents["README.md"] = text("README.md", "# Title\nSecond line\n");
    show();
    fireEvent.click(await screen.findByRole("button", { name: /^README\.md/ }));
    const preview = await screen.findByRole("region", { name: "README.md" });
    // A Markdown file renders as a document; the renderer loads first (WEB-U-014).
    await settleLazy();
    expect(
      within(preview).getByRole("heading", { name: "Title" }),
    ).toBeVisible();
    expect(within(preview).getByText("Second line")).toBeVisible();
    expect(
      within(preview).getByRole("link", { name: "Download" }),
    ).toHaveAttribute(
      "href",
      `/api/v1/conversations/${conversationId}/files/download?path=README.md`,
    );
    fireEvent.click(
      within(screen.getByRole("navigation", { name: "Folder path" })).getByRole(
        "button",
        { name: "Workspace" },
      ),
    );
    expect(
      await screen.findByRole("list", { name: /^Files in/ }),
    ).toBeVisible();
  });

  it.each([
    [
      text("README.md", null),
      "This file can't be previewed. Download it to open it.",
    ],
    [text("README.md", "", { size: 0 }), "This file is empty."],
    [
      text("README.md", "partial", { size: 900_000, truncated: true }),
      "Showing the first 512 kB.",
    ],
    [refusal(404, "not_found"), "This file is no longer there."],
  ])("says plainly what a preview cannot show", async (answer, copy) => {
    contents["README.md"] = answer;
    show();
    fireEvent.click(await screen.findByRole("button", { name: /^README\.md/ }));
    expect(await screen.findByText(copy)).toBeVisible();
  });

  it("loads more entries from the cursor", async () => {
    folders[""] = [
      page("", [entry("a.txt")], "a.txt"),
      page("", [entry("b.txt")]),
    ];
    show();
    fireEvent.click(
      await screen.findByRole("button", { name: "Show more files" }),
    );
    await waitFor(async () =>
      expect(await listed()).toEqual(["a.txt12 B", "b.txt12 B"]),
    );
    expect(fetch.mock.calls[1]?.[0] as string).toContain("after=a.txt");
    expect(
      screen.queryByRole("button", { name: "Show more files" }),
    ).toBeNull();
  });

  it.each([
    [
      page("", []),
      "No files yet. Files you attach and files the agent writes appear here.",
    ],
    [
      refusal(409, "files_unavailable"),
      "Files are not available in this environment.",
    ],
    [refusal(500, "internal"), "The files could not be loaded."],
  ])("shows the empty and refused states", async (answer, copy) => {
    folders[""] = [answer];
    show();
    expect(await screen.findByText(copy)).toBeVisible();
  });

  it("offers the way back when a folder disappears", async () => {
    folders.src = [refusal(404, "not_found")];
    show();
    fireEvent.click(await screen.findByRole("button", { name: "src" }));
    expect(
      await screen.findByText("This folder is no longer there."),
    ).toBeVisible();
    fireEvent.click(
      screen.getByRole("button", { name: "Back to the workspace" }),
    );
    expect(
      await screen.findByRole("list", { name: /^Files in/ }),
    ).toBeVisible();
  });

  it("warns while the agent works and refreshes when the run changes", async () => {
    const { rerender } = show({ running: true, version: "run-1:running" });
    expect(
      screen.getByText("The agent is working; files may change."),
    ).toBeVisible();
    await listed();
    folders[""] = [page("", [entry("result.csv")])];
    rerender(
      <FilesPanel
        conversationId={conversationId}
        running={false}
        version="run-1:completed"
        runs={[]}
        context={{ kind: "none" }}
        onClose={vi.fn()}
      />,
    );
    await waitFor(async () =>
      expect(await listed()).toEqual(["result.csv12 B"]),
    );
    expect(
      screen.queryByText("The agent is working; files may change."),
    ).toBeNull();
  });

  it("closes from its button and with Escape", async () => {
    const { onClose } = show();
    const panel = screen.getByRole("complementary", { name: "Files" });
    fireEvent.click(within(panel).getByRole("button", { name: "Close panel" }));
    fireEvent.keyDown(await screen.findByRole("button", { name: "src" }), {
      key: "Escape",
    });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

// On a microVM task the files need the task's sandbox. With every slot in use the gateway first asks an idle sandbox to
// make room, then answers 429 busy (ADR-0030's amendment of 6 Dec 2026): the panel says it waits and asks again by
// itself, where it used to say "The files could not be loaded".
describe("WEB-U-564 a files read waits for a free slot", () => {
  const busy = (): Answer => ({
    ...refusal(429, "busy"),
    headers: { "retry-after": "1" },
  });
  const waiting = "Waiting for a free slot to open the files…";

  it("says it waits, then lists the folder once a slot is free", async () => {
    folders[""] = [busy(), busy(), page("", [entry("README.md")])];
    show();
    expect(await screen.findByText(waiting)).toBeVisible();
    expect(screen.queryByText("The files could not be loaded.")).toBeNull();
    await waitFor(
      async () => expect(await listed()).toEqual(["README.md12 B"]),
      { timeout: 6000 },
    );
    expect(fetch).toHaveBeenCalledTimes(3);
  }, 10_000);

  it("says it waits while a file's preview is busy, then shows it", async () => {
    contents["README.md"] = busy();
    show();
    fireEvent.click(await screen.findByRole("button", { name: /README/ }));
    expect(await screen.findByText(waiting)).toBeVisible();
    contents["README.md"] = text("README.md", "# Title\n");
    expect(
      await screen.findByText("Title", {}, { timeout: 6000 }),
    ).toBeVisible();
  }, 10_000);

  it("never asks again for any other refusal", async () => {
    folders[""] = [refusal(500, "internal"), page("", [entry("README.md")])];
    show();
    expect(
      await screen.findByText("The files could not be loaded."),
    ).toBeVisible();
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});

describe("WEB-U-022 files panel focus", () => {
  it("keeps focus inside the panel when an entry opens", async () => {
    contents["README.md"] = text("README.md", "# Title\n");
    const { onClose } = show();
    fireEvent.click(await screen.findByRole("button", { name: /^README\.md/ }));
    await screen.findByRole("region", { name: "README.md" });
    const panel = screen.getByRole("complementary", { name: "Files" });
    expect(panel).toContainElement(document.activeElement as HTMLElement);
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
  });

  // WEB-U-087, WEB-U-494: Escape in a preview opened wide steps back to the panel; it never closes the panel.
  it("leaves Escape inside a preview opened wide to that view", async () => {
    contents["report.html"] = text("report.html", "<p>hi</p>");
    const { onClose } = show({ target: { path: "report.html", request: 1 } });
    const panel = screen.getByRole("complementary", { name: "Files" });
    fireEvent.click(
      await within(panel).findByRole("button", { name: "Expand" }),
    );
    fireEvent.keyDown(
      within(panel).getByRole("button", { name: "Full width" }),
      { key: "Escape" },
    );
    expect(onClose).not.toHaveBeenCalled();
    expect(panel).not.toHaveAttribute("data-split");
  });
});

/** The task layout's width the split measures, as the page gives it. */
function layoutWidth(width: number) {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    () => ({
      left: 0,
      top: 0,
      right: width,
      bottom: 800,
      width,
      height: 800,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }),
  );
}

// WEB-U-494 (18.1): Expand turns the panel into a split beside the chat, in place of a dialog: the same element made
// wider, so the preview is never remounted (a page's scripts run once). Its header names the file and offers
// Download, Full width and Close; the divider is a separator the keys move; Escape steps back once, from the file's
// side only. Below the breakpoint there is no split, and a back arrow is the one way back.
describe("WEB-U-494 the split view", () => {
  beforeEach(() => {
    localStorage.clear();
    layoutWidth(1020);
  });
  afterEach(() => vi.restoreAllMocks());

  async function opened() {
    contents["README.md"] = text("README.md", "# Title\nSecond line\n");
    const view = show({ docks: true }, "member");
    fireEvent.click(await screen.findByRole("button", { name: /^README\.md/ }));
    const preview = await screen.findByRole("region", { name: "README.md" });
    await settleLazy();
    const panel = screen.getByRole("complementary", { name: "Files" });
    return { ...view, panel, preview };
  }

  it("expands into a split with its own header, the preview kept", async () => {
    const { panel, preview } = await opened();
    const line = within(preview).getByText("Second line");
    fireEvent.click(within(panel).getByRole("button", { name: "Expand" }));
    expect(panel).toHaveAttribute("data-split", "split");
    expect(panel.style.getPropertyValue("--split-share")).toBe("0.6");
    // The tabs and the folder path give way to the split's header; focus is on the file's name.
    expect(within(panel).queryByRole("tablist")).toBeNull();
    const heading = within(panel).getByRole("heading", { name: "README.md" });
    expect(heading).toHaveFocus();
    for (const name of ["Full width", "Close the file"])
      expect(within(panel).getByRole("button", { name })).toBeVisible();
    expect(within(panel).getByRole("link", { name: "Download" })).toBeVisible();
    // The very same preview: nothing was remounted.
    expect(within(panel).getByText("Second line")).toBe(line);
    const divider = within(panel).getByRole("separator", {
      name: "Resize the file beside the chat",
    });
    expect(divider).toHaveAttribute("aria-orientation", "vertical");
    expect(divider).toHaveAttribute("aria-valuenow", "60");
    expect(divider).toHaveAttribute("aria-valuetext", "File 60%, chat 40%");
  });

  it("goes full width and back, then back to the panel, by buttons and by Escape", async () => {
    const { panel, onClose } = await opened();
    fireEvent.click(within(panel).getByRole("button", { name: "Expand" }));
    fireEvent.click(within(panel).getByRole("button", { name: "Full width" }));
    expect(panel).toHaveAttribute("data-split", "full");
    const toggle = within(panel).getByRole("button", { name: "Show chat" });
    expect(toggle).toHaveFocus();
    expect(within(panel).getByRole("status")).toHaveTextContent(
      "The chat is hidden.",
    );
    expect(within(panel).queryByRole("separator")).toBeNull();
    fireEvent.keyDown(toggle, { key: "Escape" });
    expect(panel).toHaveAttribute("data-split", "split");
    expect(
      within(panel).getByRole("button", { name: "Full width" }),
    ).toHaveFocus();
    expect(within(panel).getByRole("status")).toHaveTextContent(
      "The chat is back.",
    );
    fireEvent.keyDown(
      within(panel).getByRole("button", { name: "Full width" }),
      { key: "Escape" },
    );
    expect(panel).not.toHaveAttribute("data-split");
    expect(within(panel).getByRole("button", { name: "Expand" })).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();
    // Close does the same from the split.
    fireEvent.click(within(panel).getByRole("button", { name: "Expand" }));
    fireEvent.click(
      within(panel).getByRole("button", { name: "Close the file" }),
    );
    expect(panel).not.toHaveAttribute("data-split");
    expect(within(panel).getByRole("button", { name: "Expand" })).toHaveFocus();
  });

  it("moves the divider by its keys and remembers the share for the user", async () => {
    const { panel } = await opened();
    fireEvent.click(within(panel).getByRole("button", { name: "Expand" }));
    const divider = within(panel).getByRole("separator");
    fireEvent.keyDown(divider, { key: "ArrowLeft" });
    expect(divider).toHaveAttribute("aria-valuenow", "62");
    expect(panel.style.getPropertyValue("--split-share")).toBe("0.62");
    fireEvent.keyDown(divider, { key: "Home" });
    expect(divider).toHaveAttribute(
      "aria-valuenow",
      String(Math.round((1 - 360 / 1020) * 100)),
    );
    fireEvent.keyDown(divider, { key: "Enter" });
    expect(divider).toHaveAttribute("aria-valuenow", "60");
    fireEvent.keyDown(divider, { key: "ArrowRight", shiftKey: true });
    expect(divider).toHaveAttribute("aria-valuenow", "50");
    expect(localStorage.getItem("tqa.files-split.user-1")).toBe("0.5");
  });

  it("WEB-U-767 opens an answer's picture wide at once, and takes the focus", async () => {
    contents["README.md"] = text("README.md", "# Title\n");
    const target = { path: "README.md", request: 1, wide: true };
    show({ docks: true, target }, "member");
    const panel = screen.getByRole("complementary", { name: "Files" });
    expect(panel).toHaveAttribute("data-split", "split");
    // Taken now: once the file has loaded, its preview inside is a region of the same name.
    const body = screen.getByRole("region", { name: "README.md" });
    expect(body).toHaveFocus();
    await settleLazy();
    expect(body).toHaveFocus();
    // Escape steps back once, to the panel, and stays there.
    fireEvent.keyDown(body, { key: "Escape" });
    expect(panel).not.toHaveAttribute("data-split");
  });

  it("WEB-U-767 opens a saved screen wide from the Screen tab too", async () => {
    contents["README.md"] = text("README.md", "# Title\n");
    const view = show(
      { docks: true, desktop: true, tab: "screen", onTab: vi.fn() },
      "member",
    );
    const target = { path: "README.md", request: 1, wide: true };
    view.rerender(
      <FilesPanel
        conversationId={conversationId}
        running={false}
        version="idle"
        runs={[]}
        context={{ kind: "none" }}
        onClose={vi.fn()}
        docks
        desktop
        tab="files"
        onTab={vi.fn()}
        target={target}
      />,
    );
    expect(
      screen.getByRole("complementary", { name: "Files" }),
    ).toHaveAttribute("data-split", "split");
    await settleLazy();
  });

  it("WEB-U-767 opens an answer's other files in the panel, as Open does", () => {
    contents["README.md"] = text("README.md", "# Title\n");
    const target = { path: "README.md", request: 1, wide: false };
    show({ docks: true, target }, "member");
    const panel = screen.getByRole("complementary", { name: "Files" });
    expect(panel).not.toHaveAttribute("data-split");
    expect(panel).toContainElement(document.activeElement as HTMLElement);
  });

  it("offers no split below the breakpoint, and a back arrow in place of the close button", async () => {
    contents["README.md"] = text("README.md", "# Title\n");
    const { onClose } = show({ docks: false }, "member");
    fireEvent.click(await screen.findByRole("button", { name: /^README\.md/ }));
    await screen.findByRole("region", { name: "README.md" });
    const panel = screen.getByRole("complementary", { name: "Files" });
    expect(within(panel).queryByRole("button", { name: "Expand" })).toBeNull();
    expect(
      within(panel).queryByRole("button", { name: "Close panel" }),
    ).toBeNull();
    fireEvent.click(
      within(panel).getByRole("button", { name: "Back to the chat" }),
    );
    expect(onClose).toHaveBeenCalledOnce();
  });
});

describe("WEB-U-024 files panel tabs", () => {
  it("switches between the workspace files and the runs' changes", async () => {
    show({ runs: [] });
    const tabs = screen.getByRole("tablist", { name: "Task views" });
    expect(within(tabs).getByRole("tab", { name: "Files" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await listed();
    fireEvent.click(within(tabs).getByRole("tab", { name: "Changes" }));
    expect(within(tabs).getByRole("tab", { name: "Changes" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    // The changes view loads when its tab first opens (WEB-U-014).
    await settleLazy();
    await waitFor(() =>
      expect(
        screen.getByRole("tabpanel", { name: "Changes" }),
      ).toHaveTextContent(
        "No runs yet. The files a run changes appear here after it starts.",
      ),
    );
    expect(
      screen.queryByRole("navigation", { name: "Folder path" }),
    ).toBeNull();
  });
});

describe("WEB-U-046 what the agent read", () => {
  it("shows what the latest run loaded under its own heading, no tab chosen, and nothing to refresh", async () => {
    show({
      context: {
        kind: "report",
        startedAt: "2026-01-01T00:00:00Z",
        report: {
          instructions: [{ path: "AGENTS.md", truncated: false }],
          skills: [],
          skipped: [],
        },
      },
      tab: "context",
    });
    const tabs = screen.getByRole("tablist", { name: "Task views" });
    const tab = (name: string) => within(tabs).getByRole("tab", { name });
    // It comes from the task's menu, so the strip keeps room for the names of its own views (WEB-E2E-384).
    expect(within(tabs).queryByRole("tab", { selected: true })).toBeNull();
    expect(
      screen.getByRole("heading", { name: "What the agent read" }),
    ).toBeVisible();
    const panel = screen.getByRole("region", { name: "What the agent read" });
    expect(await within(panel).findByText("AGENTS.md")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Refresh files" })).toBeNull();
    // The way back: any of the views.
    fireEvent.click(tab("Files"));
    expect(tab("Files")).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByText("What the agent read")).toBeNull();
    fireEvent.keyDown(tab("Files"), { key: "ArrowRight" });
    expect(tab("Changes")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: "Refresh files" })).toBeVisible();
  });

  it.each([
    [{ kind: "none" } as const],
    [{ kind: "loading" } as const],
    [{ kind: "nothing", startedAt: "2026-01-01T00:00:00Z" } as const],
    [
      {
        kind: "report" as const,
        startedAt: "2026-01-01T00:00:00Z",
        report: {
          instructions: contextLoaded.instructions,
          skills: contextLoaded.skills,
          skipped: [],
        },
      },
    ],
  ])("is never a tab: %o", (context) => {
    show({ context });
    const tabs = screen.getByRole("tablist", { name: "Task views" });
    expect(
      within(tabs)
        .getAllByRole("tab")
        .map((tab) => tab.textContent),
    ).toEqual(["Files", "Changes"]);
  });

  it("shows the Files tab when there is nothing the agent read", () => {
    show({ context: { kind: "none" }, tab: "context", onTab: vi.fn() });
    expect(screen.getByRole("tab", { name: "Files" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
  });
  it.each([true, false])(
    "WEB-U-838: a task in a microVM (%s) says that it gets no skills yet",
    async (microVm) => {
      show({
        context: {
          kind: "report",
          startedAt: "2026-01-01T00:00:00Z",
          report: {
            instructions: contextLoaded.instructions,
            skills: [],
            skipped: [],
          },
        },
        transcript: { ...emptyTranscript(), microVm },
        tab: "context",
        onTab: vi.fn(),
      });
      const panel = screen.getByRole("region", {
        name: "What the agent read",
      });
      expect(await within(panel).findByText("AGENTS.md")).toBeVisible();
      const said = within(panel).queryByText(/Skills aren’t available/);
      if (microVm) expect(said).toBeVisible();
      else expect(said).toBeNull();
    },
  );

  // Why a folder was left out is for an administrator, who can fix it; anyone else sees it wasn't loaded.
  it.each([
    ["admin", true],
    ["member", false],
  ] as const)("as %s, shows why a folder was left out: %s", (role, reason) => {
    show(
      {
        context: {
          kind: "report",
          startedAt: "2026-01-01T00:00:00Z",
          report: {
            instructions: [],
            skills: [],
            skipped: contextLoaded.skipped,
          },
        },
        tab: "context",
        onTab: vi.fn(),
      },
      role,
    );
    const panel = screen.getByRole("region", {
      name: "What the agent read",
    });
    expect(panel).toHaveTextContent("pdf-report");
    if (reason) expect(panel).toHaveTextContent("No SKILL.md in the folder.");
    else expect(panel).not.toHaveTextContent(/SKILL\.md/);
  });
});

// A finished turn's Open shows that file's preview, and asking again shows it again.
describe("WEB-U-022 opening a file from elsewhere", () => {
  it("opens the target's folder and preview, again on a new request", async () => {
    contents["src/app.py"] = text("src/app.py", "print('hello')\n");
    const view = show({ target: { path: "src/app.py", request: 1 } });
    expect(await screen.findByRole("region", { name: "app.py" })).toBeVisible();
    fireEvent.click(
      within(screen.getByRole("navigation", { name: "Folder path" })).getByRole(
        "button",
        { name: "Workspace" },
      ),
    );
    await listed();
    view.rerender(
      <FilesPanel
        conversationId={conversationId}
        running={false}
        version="idle"
        runs={[]}
        context={{ kind: "none" }}
        onClose={view.onClose}
        target={{ path: "src/app.py", request: 2 }}
      />,
    );
    expect(await screen.findByRole("region", { name: "app.py" })).toBeVisible();
  });
});

// WEB-U-083: a path outside the workspace says so plainly, and nothing is fetched for it.
describe("WEB-U-083 a file outside the workspace", () => {
  it("says it can't be shown here and asks for nothing", async () => {
    show({ target: { path: "/etc/motd", request: 1, outside: true } });
    expect(
      await screen.findByText(
        "That file is outside this task’s workspace, so it can’t be shown here.",
      ),
    ).toBeVisible();
    expect(screen.queryByText("This file is no longer there.")).toBeNull();
    expect(JSON.stringify(fetch.mock.calls)).not.toContain("motd");
  });
});

// The Context tab is there only when a run loaded something to show.
