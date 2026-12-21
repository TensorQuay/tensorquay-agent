import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { QueuedMessage } from "../protocol/generated/api";

import { Composer, type HeldMessages } from "./Composer";
import type { Transcript } from "./types";

const defaults = {
  run: { id: null, status: "idle" } as Transcript["run"],
  sandbox: "ready" as const,
  sending: false,
  cancelling: false,
  onSend: vi.fn(() => Promise.resolve(true)),
  onStop: vi.fn(() => Promise.resolve()),
};

// TEST: WEB-U-586
// WEB-U-586 (decided on 15 Dec 2026, WEB-U-273's rule): a waiting message's ✕ (its Cancel before the waiting block,
// 18.6.0), or a dropped one's Send again or Dismiss, pressed from the keyboard takes its row away; the focus goes to the
// message box, as Stop and send now's does, not to the page. A focus the person moved elsewhere stays there.
describe("WEB-U-586 a waiting or dropped message's action whose row goes", () => {
  const running: Transcript["run"] = { id: "run-1", status: "running" };
  const me = { id: "u-me", email: "me@example.invalid" };
  const one = (state: QueuedMessage["state"]): QueuedMessage => ({
    id: "q-1",
    text: "also check the logs",
    attachments: [],
    author: me,
    created_at: "2026-12-01T06:00:00Z",
    state,
    ...(state === "dropped" ? { reason: "run_cancelled" as const } : {}),
  });
  const list = (
    held: readonly QueuedMessage[],
    dropped: readonly QueuedMessage[],
  ): HeldMessages => ({
    held,
    dropped,
    me: me.id,
    canCancel: () => true,
    notice: null,
    onCancel: vi.fn(),
    onSendAgain: vi.fn(),
  });

  it.each([
    ["Remove: also check the logs", "held"],
    ["Send again", "dropped"],
    ["Dismiss", "dropped"],
  ] as const)(
    "%s hands the focus to the box when its row goes",
    (name, state) => {
      const rows = (items: readonly QueuedMessage[]) =>
        state === "held" ? list(items, []) : list([], items);
      const { rerender } = render(
        <Composer {...defaults} run={running} held={rows([one(state)])} />,
      );
      screen.getByRole("button", { name }).focus();
      rerender(<Composer {...defaults} run={running} held={rows([])} />);
      expect(screen.getByRole("textbox", { name: "Message" })).toHaveFocus();
    },
  );

  it("leaves the focus where the person moved it when the row goes", () => {
    const page = (items: readonly QueuedMessage[]) => (
      <>
        <Composer {...defaults} run={running} held={list(items, [])} />
        <button type="button">Elsewhere</button>
      </>
    );
    const { rerender } = render(page([one("held")]));
    screen.getByRole("button", { name: "Elsewhere" }).focus();
    rerender(page([]));
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
    expect(screen.getByRole("textbox", { name: "Message" })).not.toHaveFocus();
  });
});
