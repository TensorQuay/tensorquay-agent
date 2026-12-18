import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { conversationId } from "../test/frames";

import { LazyFilesPanel } from "./LazyFilesPanel";
import { FILES_PANEL_ID } from "./use-files-panel";

/** Whether the panel's code fails to arrive, as when its chunk can't be fetched offline, or fails as it draws. */
const broken = vi.hoisted((): { now: string } => ({ now: "" }));
vi.mock("./FilesPanel", () => ({
  get FilesPanel() {
    if (broken.now === "load") throw new Error("chunk failed");
    return function Panel() {
      if (broken.now === "render") throw new Error("render failed");
      return <p>{"The workspace's files"}</p>;
    };
  },
}));

beforeEach(() => {
  // React reports the caught error; the boundary is what is under test.
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});
afterEach(() => {
  vi.restoreAllMocks();
});

// A pass over the pages before 17.0: offline, the files panel's error replaced the whole panel, its header too: no
// name, no close, the text flush at its top edge. The failure keeps the panel's frame, its name and its close, and Try
// again loads it.
describe("WEB-U-253 the files panel keeps its header above an error", () => {
  // A failed load was tested as a failed render only, and Try again never asked for the code again (WEB-U-618).
  it.each([
    ["its code fails to arrive", "load"],
    ["it fails as it draws", "render"],
  ] as const)(
    "names the panel, closes it, and loads it again: %s",
    async (_, how) => {
      broken.now = how;
      const onClose = vi.fn();
      render(
        <LazyFilesPanel
          conversationId={conversationId}
          target={null}
          running={false}
          version="v"
          context={{ kind: "none" }}
          runs={[]}
          tab="files"
          onTab={() => undefined}
          onClose={onClose}
        />,
      );
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "This panel could not be displayed.",
      );
      const frame = screen.getByRole("complementary", { name: "Files" });
      expect(frame).toHaveAttribute("id", FILES_PANEL_ID);
      expect(
        screen.getByRole("heading", { level: 2, name: "Files" }),
      ).toBeVisible();
      fireEvent.click(screen.getByRole("button", { name: "Close panel" }));
      expect(onClose).toHaveBeenCalledOnce();
      broken.now = "";
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      expect(await screen.findByText("The workspace's files")).toBeVisible();
      expect(screen.queryByRole("alert")).toBeNull();
    },
  );
});
