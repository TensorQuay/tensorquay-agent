import { screen } from "@testing-library/react";
import { vi, type Mock } from "vitest";

import type { Attachments } from "../files/use-attachments";
import type { QueuedMessage } from "../protocol/generated/api";
import type { HeldMessages } from "../transcript/Composer";
import type { Transcript } from "../transcript/types";

// The waiting block's tests' shared pieces (WaitingBlock.test.tsx, waiting-stop.test.tsx).

export const running: Transcript["run"] = { id: "run-1", status: "running" };
export const idle: Transcript["run"] = { id: null, status: "idle" };
export const me = { id: "u-me", email: "me@example.invalid" };
export const other = { id: "u-other", email: "colleague@example.invalid" };
export const defaults = {
  run: running,
  sandbox: "ready" as const,
  sending: false,
  cancelling: false,
  onSend: vi.fn(() => Promise.resolve(true)),
  onStop: vi.fn(() => Promise.resolve()),
};

/** As the composer's other tests have it: no run going unless a test says so. */
export const idleDefaults = { ...defaults, run: idle };

export const waiting = (
  id: string,
  text: string,
  {
    author = me,
    state = "held",
    attachments = [],
    origin,
  }: {
    author?: { id: string; email: string };
    state?: QueuedMessage["state"];
    attachments?: string[];
    origin?: QueuedMessage["origin"];
  } = {},
): QueuedMessage => ({
  id,
  text,
  attachments,
  author,
  created_at: "2026-12-19T06:00:00Z",
  state,
  ...(state === "dropped" ? { reason: "run_cancelled" as const } : {}),
  ...(origin ? { origin } : {}),
});

export const holding = (
  overrides: Partial<HeldMessages> = {},
): HeldMessages => ({
  held: [],
  dropped: [],
  me: me.id,
  canCancel: (message) => message.author.id === me.id,
  notice: null,
  onCancel: vi.fn(),
  onSendAgain: vi.fn(),
  // Stop and send now asked the gateway to stop run-1, which the page then saw end as stopped.
  onSendNow: vi.fn(() => Promise.resolve("run-1")),
  runEnd: () => "cancelled",
  onReplace: vi.fn(() => Promise.resolve("removed" as const)),
  ...overrides,
});

/** The box's files, as the page's: what a test needs is that the waiting message's files come back as its chips. */
export function files(): Attachments & { adopt: Mock<Attachments["adopt"]> } {
  return {
    items: [],
    limit: 25 * 1024 * 1024,
    refused: 0,
    add: vi.fn(),
    remove: vi.fn(),
    clear: vi.fn(),
    adopt: vi.fn<Attachments["adopt"]>(),
    change: vi.fn(),
    fileOf: vi.fn(),
    paths: [],
    uploading: false,
    failed: false,
  };
}

export const block = () =>
  screen.getByRole("region", { name: "Waiting to send" });
export const list = () =>
  screen.getByRole("list", { name: "Messages waiting for the agent" });
export const box = () =>
  screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
