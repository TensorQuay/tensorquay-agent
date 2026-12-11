import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { FilesPanel } from "../files/FilesPanel";
import {
  clients,
  control,
  FakeScreenClient,
  FakeSocket,
  socket,
} from "../test/screen-socket";

vi.mock("@novnc/novnc", () => ({ default: FakeScreenClient }));
vi.mock("../api/stream", () => ({
  openScreenSocket: (path: string) => new FakeSocket(path),
}));

beforeEach(() => {
  FakeSocket.opened = [];
  clients.length = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(() =>
      Promise.resolve(
        Response.json({ error: { code: "not_found" } }, { status: 404 }),
      ),
    ),
  );
});
afterEach(() => {
  vi.unstubAllGlobals();
});

async function shown() {
  const onClose = vi.fn();
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const view = render(
    <QueryClientProvider client={cache}>
      <FilesPanel
        conversationId="task-1"
        running={false}
        version="idle"
        runs={[]}
        context={{ kind: "none" }}
        onClose={onClose}
        tab="screen"
        desktop
      />
    </QueryClientProvider>,
  );
  await screen.findByRole("region", { name: "Screen" });
  await act(async () => {
    socket().open();
    await Promise.resolve();
  });
  const panel = view.container.querySelector(".files-panel") as HTMLElement;
  return { panel, onClose };
}

// WEB-U-565 (10 Dec 2026, the owner's report): the Screen tab's Expand opened a dialog over the page, while a file's
// Expand opens a split beside the chat and then the full width. One way now: the Files panel's split, for both.
describe("WEB-U-565 the Screen tab expands as a file does", () => {
  it("opens the split and the full width in the panel, its tabs giving way to the screen's header", async () => {
    const { panel } = await shown();
    expect(panel).not.toHaveAttribute("data-split");
    expect(screen.getByRole("tab", { name: "Screen" })).toBeVisible();
    fireEvent.click(await screen.findByRole("button", { name: "Expand" }));
    expect(panel).toHaveAttribute("data-split", "split");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("tab")).toBeNull();
    expect(screen.getByRole("heading", { name: "Screen" })).toHaveFocus();
    // The divider between the chat and the screen, as beside a file.
    expect(screen.getByRole("separator")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Full width" }));
    expect(panel).toHaveAttribute("data-split", "full");
    expect(screen.queryByRole("separator")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Back to the panel" }));
    expect(panel).not.toHaveAttribute("data-split");
    expect(screen.getByRole("tab", { name: "Screen" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Expand" })).toHaveFocus();
    expect(FakeSocket.opened).toHaveLength(1);
  });

  it("steps back on Escape: the full width, the split, the panel; then closes the panel", async () => {
    const { panel, onClose } = await shown();
    fireEvent.click(await screen.findByRole("button", { name: "Expand" }));
    fireEvent.click(screen.getByRole("button", { name: "Full width" }));
    fireEvent.keyDown(screen.getByRole("button", { name: "Show chat" }), {
      key: "Escape",
    });
    expect(panel).toHaveAttribute("data-split", "split");
    fireEvent.keyDown(screen.getByRole("button", { name: "Full width" }), {
      key: "Escape",
    });
    expect(panel).not.toHaveAttribute("data-split");
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("button", { name: "Expand" }), {
      key: "Escape",
    });
    expect(onClose).toHaveBeenCalledOnce();
  });

  // While this tab has control and the keyboard is in the screen, an Escape is the desktop's (a menu or a dialog
  // there; twice gives the keyboard back to the page): it never steps the split back or closes the panel.
  it("leaves an Escape inside the controlled picture to the desktop", async () => {
    const { panel, onClose } = await shown();
    fireEvent.click(await screen.findByRole("button", { name: "Expand" }));
    fireEvent.click(screen.getByRole("button", { name: "Take over" }));
    act(() => socket().frame(control("you")));
    // The screen client's own focusable surface, inside the picture, holds the keyboard.
    const surface = document.createElement("canvas");
    surface.tabIndex = 0;
    screen.getByRole("application").appendChild(surface);
    surface.focus();
    fireEvent.keyDown(surface, { key: "Escape" });
    expect(panel).toHaveAttribute("data-split", "split");
    // The keyboard back on the page: Escape steps back.
    fireEvent.keyDown(screen.getByRole("button", { name: "Hand back" }), {
      key: "Escape",
    });
    expect(panel).not.toHaveAttribute("data-split");
    expect(onClose).not.toHaveBeenCalled();
  });

  // Escape twice gives the keyboard back to the page. Expanded, it lands on the panel, so one more steps the split
  // back, as it closed the dialog before. Docked, it lands nowhere in the panel: a third press, common when leaving a
  // menu on the desktop, must not close the panel and with it hand the desktop back (the review of 10 Dec 2026).
  it("lands the keyboard on the panel after Escape twice only when expanded", async () => {
    const { panel, onClose } = await shown();
    fireEvent.click(screen.getByRole("button", { name: "Take over" }));
    act(() => socket().frame(control("you")));
    const region = screen.getByRole("region", { name: "Screen" });
    const twice = () => {
      const desktop = screen.getByRole("application");
      fireEvent.keyDown(desktop, { key: "Escape" });
      fireEvent.keyDown(desktop, { key: "Escape" });
    };
    twice();
    expect(clients.at(-1)?.blur).toHaveBeenCalledOnce();
    expect(region).not.toHaveFocus();
    // The third press goes where the keyboard is: outside the panel, which stays open.
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "Expand" }));
    twice();
    expect(region).toHaveFocus();
    fireEvent.keyDown(region, { key: "Escape" });
    expect(panel).not.toHaveAttribute("data-split");
    expect(onClose).not.toHaveBeenCalled();
  });

  // Watching only, the picture takes no keys: an Escape there steps back like anywhere else in the panel.
  it("steps back on an Escape in the picture while only watching", async () => {
    const { panel } = await shown();
    fireEvent.click(await screen.findByRole("button", { name: "Expand" }));
    fireEvent.keyDown(screen.getByRole("img"), { key: "Escape" });
    expect(panel).not.toHaveAttribute("data-split");
  });
});
