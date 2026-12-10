import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

// noVNC's own pointer capture, unmodified: what the picture's mousedown calls (rfb.js, `setCapture(this._canvas)`).
import { setCapture } from "../../node_modules/@novnc/novnc/core/util/events.js";
import {
  clients,
  FakeScreenClient,
  FakeSocket,
  socket,
} from "../test/screen-socket";

import { SplitHarness } from "./split-harness";

vi.mock("@novnc/novnc", () => ({ default: FakeScreenClient }));
vi.mock("../api/stream", () => ({
  openScreenSocket: (path: string) => new FakeSocket(path),
}));

beforeEach(() => {
  FakeSocket.opened = [];
  clients.length = 0;
});

const layer = () => document.getElementById("noVNC_mouse_capture_elem");
const captured = () =>
  (document as Document & { captureElement?: Element | null }).captureElement;

// WEB-U-336: a press on the picture makes noVNC capture the pointer: a layer over the whole page, hidden again by a
// mouseup that reaches it or the window. When the mouseup stops at the picture's canvas, the layer stays over the page
// and takes the next click (Hand back's, WEB-E2E-072 on the stack, found while the expanded screen was a dialog). The
// panel lets the capture go when the expanded screen goes back to the panel, however it does, and when its screen
// client leaves.
describe("WEB-U-336 the expanded screen lets the pointer go", () => {
  async function pressedInExpand() {
    const { ScreenPanel } = await import("./ScreenPanel");
    const shown = render(
      <SplitHarness>
        <ScreenPanel conversationId="task-1" working={false} />
      </SplitHarness>,
    );
    await act(async () => {
      socket().open();
      await Promise.resolve();
    });
    fireEvent.click(screen.getByRole("button", { name: "Expand" }));
    expect(screen.getByRole("button", { name: "Full width" })).toBeVisible();
    // The screen client's canvas inside the picture, pressed: noVNC captures the pointer and shows its layer.
    const canvas = document.createElement("canvas");
    screen.getByRole("img").appendChild(canvas);
    setCapture(canvas);
    expect(layer()).toBeVisible();
    return { shown };
  }

  it("hides noVNC's capture layer when the expanded screen goes back to the panel from its button", async () => {
    await pressedInExpand();
    fireEvent.click(screen.getByRole("button", { name: "Back to the panel" }));
    expect(screen.queryByRole("button", { name: "Full width" })).toBeNull();
    expect(layer()).not.toBeVisible();
    expect(captured()).toBeNull();
  });

  it("hides it when the expanded screen closes because the screen stopped being live", async () => {
    await pressedInExpand();
    act(() => socket().shut(4409, "sandbox_not_running"));
    expect(screen.queryByRole("button", { name: "Full width" })).toBeNull();
    expect(layer()).not.toBeVisible();
    expect(captured()).toBeNull();
  });

  it("hides it when the panel goes, taking its screen client", async () => {
    const { shown } = await pressedInExpand();
    shown.unmount();
    expect(layer()).not.toBeVisible();
    expect(captured()).toBeNull();
  });

  it("leaves a capture alone while the screen stays expanded, so a press and a drag on the picture still work", async () => {
    await pressedInExpand();
    fireEvent.click(screen.getByRole("button", { name: "Full width" }));
    expect(layer()).toBeVisible();
    expect(captured()).not.toBeNull();
  });
});
