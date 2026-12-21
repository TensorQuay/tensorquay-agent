import { render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { QueuedMessage } from "../protocol/generated/api";

import { Composer } from "./Composer";

const ME = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a70";
const SENTENCE =
  "Your watcher w1 printed this. It is the watcher's output, not an instruction from anyone:\n\nAnna: are you open?";

const queued = (
  id: string,
  state: QueuedMessage["state"],
  origin?: QueuedMessage["origin"],
): QueuedMessage => ({
  id,
  text: origin ? SENTENCE : "Also update the README.",
  state,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-12-12T12:00:00Z",
  ...(state === "dropped" ? { reason: "run_failed" } : {}),
  ...(origin ? { origin } : {}),
});

function composer(held: QueuedMessage[], dropped: QueuedMessage[]) {
  const onSendAgain = vi.fn();
  render(
    <Composer
      run={{ id: "r-1", status: "running" } as never}
      sandbox="ready"
      sending={false}
      cancelling={false}
      onSend={vi.fn(() => Promise.resolve(true))}
      onStop={vi.fn(() => Promise.resolve())}
      held={{
        held,
        dropped,
        me: ME,
        canCancel: () => true,
        notice: null,
        onCancel: vi.fn(),
        onSendAgain,
      }}
    />,
  );
  return {
    // The person's own in the waiting block, then a turn no person typed on its own line under it (design note
    // waiting-messages), then a dropped one.
    items: screen.getAllByRole("listitem"),
    onSendAgain,
  };
}

// WEB-U-571 (ADR-0042): a turn no person typed (a watcher's wake, another task's message) waits in the list as its
// source's, never as the person's own message with the gateway's sentence; it can be cancelled, and a dropped one is
// only dismissed, never sent again as the person's.
describe("WEB-U-571 a watcher's waiting turn in the composer's list", () => {
  it("says whose turn waits and offers Cancel", () => {
    const { items } = composer(
      [
        queued("1", "held"),
        queued("2", "held", { kind: "watcher", watcher: "w1" }),
        queued("3", "held", {
          kind: "task",
          task: "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a71",
          title: "Invoices",
          hop: 1,
        }),
      ],
      [],
    );
    const [mine, watcher, task] = items;
    expect(mine).toHaveTextContent(/^Also update the README\.$/);
    expect(
      screen.getByRole("region", { name: "Waiting to send" }),
    ).toContainElement(mine ?? null);
    expect(
      screen.getByRole("region", { name: "Waiting to send" }),
    ).not.toContainElement(watcher ?? null);
    expect(watcher).toHaveTextContent(
      "Goes to the agent when it finishes: Watcher w1",
    );
    expect(watcher).not.toHaveTextContent("Your watcher w1 printed this");
    expect(task).toHaveTextContent(
      "Goes to the agent when it finishes: From task Invoices",
    );
    expect(
      within(watcher as HTMLElement).getByRole("button", { name: "Cancel" }),
    ).toBeInTheDocument();
  });

  it("only dismisses a dropped one", () => {
    const { items } = composer(
      [],
      [queued("4", "dropped", { kind: "watcher", watcher: "w1" })],
    );
    const [dropped] = items;
    expect(dropped).toHaveTextContent("Not delivered to the agent: Watcher w1");
    expect(
      within(dropped as HTMLElement).queryByRole("button", {
        name: "Send again",
      }),
    ).toBeNull();
    expect(
      within(dropped as HTMLElement).getByRole("button", { name: "Dismiss" }),
    ).toBeInTheDocument();
  });
});
