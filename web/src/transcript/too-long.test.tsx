import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import type { QueuedMessage } from "../protocol/generated/api";

import { Composer } from "./Composer";
import { OptimisticMessage } from "./OptimisticMessage";

// The gateway's limit for one message is 65,536 bytes: that many plain letters, but only 21,845 Chinese characters.
const LIMIT = 65_536;
const WORDS =
  "The message is too long. Shorten it, or attach the text as a file.";

const defaults = {
  run: { id: null, status: "idle" as const },
  sandbox: "ready" as const,
  sending: false,
  cancelling: false,
  onSend: vi.fn(() => Promise.resolve(true)),
  onStop: vi.fn(() => Promise.resolve()),
};
const box = () => screen.getByRole("textbox", { name: "Message" });
const type = (value: string) => fireEvent.change(box(), { target: { value } });

describe("WEB-U-815 a text too long to send", () => {
  it.each([
    ["Chinese", "\u4f1a".repeat(21_846), "\u4f1a".repeat(21_845)],
    ["plain letters", "a".repeat(LIMIT + 1), "a".repeat(LIMIT)],
    ["emoji", "\u{1f600}".repeat(16_385), "\u{1f600}".repeat(16_384)],
  ])(
    "says so beside the box before anything is sent: %s",
    async (_, over, fits) => {
      const onSend = vi.fn(() => Promise.resolve(true));
      render(<Composer {...defaults} onSend={onSend} />);
      type(over);
      expect(screen.getByRole("status")).toHaveTextContent(WORDS);
      expect(box()).toHaveAccessibleDescription(WORDS);
      expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
      fireEvent.keyDown(box(), { key: "Enter" });
      expect(onSend).not.toHaveBeenCalled();
      expect(box()).toHaveValue(over);
      type(fits);
      expect(screen.queryByText(WORDS)).toBeNull();
      expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
      fireEvent.keyDown(box(), { key: "Enter" });
      await waitFor(() => expect(onSend).toHaveBeenCalledOnce());
      expect(onSend).toHaveBeenCalledWith(fits);
    },
  );

  it("takes a long paste whole, so nothing is cut off without a word", () => {
    render(<Composer {...defaults} />);
    expect(box()).not.toHaveAttribute("maxlength");
  });

  it("offers nothing to send it by while the agent works, and Stop stays", () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const held = {
      held: [],
      dropped: [],
      me: "u-me",
      canCancel: () => true,
      notice: null,
      onCancel: vi.fn(),
      onSendAgain: vi.fn(),
    };
    const run = { id: "run-1", status: "running" as const };
    render(<Composer {...defaults} run={run} onSend={onSend} held={held} />);
    type("a".repeat(LIMIT));
    expect(
      screen.getByRole("button", { name: "Send after this" }),
    ).toBeVisible();
    type("a".repeat(LIMIT + 1));
    expect(
      screen.queryByRole("button", { name: "Send after this" }),
    ).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent(WORDS);
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(onSend).not.toHaveBeenCalled();
  });

  it("leaves the waiting message where it is when its edit is too long", () => {
    const onReplace = vi.fn(() => Promise.resolve("removed" as const));
    const waiting: QueuedMessage = {
      id: "1",
      text: "File this.",
      attachments: [],
      author: { id: "u-me", email: "me@example.invalid" },
      created_at: "2026-12-26T01:00:00Z",
      state: "held",
    };
    render(
      <Composer
        {...defaults}
        run={{ id: "run-1", status: "running" }}
        held={{
          held: [waiting],
          dropped: [],
          me: "u-me",
          canCancel: () => true,
          notice: null,
          onCancel: vi.fn(),
          onSendAgain: vi.fn(),
          onReplace,
        }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit: File this." }));
    type("a".repeat(LIMIT + 1));
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(onReplace).not.toHaveBeenCalled();
    expect(box()).toHaveValue("a".repeat(LIMIT + 1));
  });
});

describe("WEB-U-816 a message the gateway found too long", () => {
  it.each([
    ["body_too_large", 413, 0],
    // WEB-U-845: where only microVMs run, the same Desktop is refused again.
    ["desktop_needs_docker", 409, 0],
    ["store_unavailable", 503, 1],
  ])("%s: Retry only where it can help", (code, status, retries) => {
    render(
      <OptimisticMessage
        text="A long list"
        failed
        message="Why."
        error={new ApiError(status, code, "")}
        onRetry={vi.fn()}
      />,
    );
    expect(
      screen.queryAllByRole("button", { name: "Retry message" }),
    ).toHaveLength(retries);
  });
});
