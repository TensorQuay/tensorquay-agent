import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { QueuedMessage } from "../protocol/generated/api";
import {
  idle,
  other,
  defaults,
  idleDefaults,
  waiting,
  holding,
  list,
  box,
} from "../test/waiting";

import { Composer, type HeldMessages } from "./Composer";
import type { Transcript } from "./types";

// The waiting block (design note waiting-messages, the Product Owner's approved mock-up of 18 Dec 2026): the messages a
// person sent while the agent works stand in one "Waiting to send" block over the message box, said once, as the one
// message the agent gets; one Stop and send now; ✕ removes one; a click puts one in the box to edit, and it keeps
// waiting until the edit is sent.
// This file: Stop and send now, and an edit left or overtaken; the block itself is in WaitingBlock.test.tsx.

afterEach(() => vi.restoreAllMocks());

describe("WEB-U-648 one Stop and send now says that it stops the agent, and says afterwards what happened", () => {
  it("is there while the run goes on and the person may cancel one of the messages", () => {
    const { rerender } = render(
      <Composer
        {...defaults}
        held={holding({
          held: [
            waiting("1", "Also update the README."),
            waiting("2", "Add the licence.", { author: other }),
          ],
        })}
      />,
    );
    expect(
      screen.getByRole("button", { name: "Stop and send now" }),
    ).toBeEnabled();
    // Only another person's, and not the task's owner: nothing of theirs to stop the run for.
    rerender(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("2", "Add the licence.", { author: other })],
        })}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
    // No run going.
    rerender(
      <Composer
        {...defaults}
        run={idle}
        held={holding({ held: [waiting("1", "Also update the README.")] })}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
  });

  it("asks once, then says once that it stopped the agent, when the run's end was a stop", async () => {
    const onSendNow = vi.fn(() => Promise.resolve("run-1"));
    const runEnd = vi.fn(() => "cancelled" as const);
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [
            waiting("1", "Also update the README."),
            waiting("2", "And the changelog."),
          ],
          onSendNow,
          runEnd,
        })}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop and send now" }));
    expect(onSendNow).toHaveBeenCalledOnce();
    const said = await screen.findAllByText(
      "Stopped the agent and sent your waiting messages as one. What it had done is kept.",
    );
    expect(said).toHaveLength(1);
    expect(runEnd).toHaveBeenCalledWith("run-1");
  });

  // The Product Owner's call of 19 Dec 2026: "Stopped" only when a run was really stopped. A run that finished by
  // itself before the stop reached it (the gateway then changes nothing), or no run to stop, is "Sent now.".
  it.each([
    ["the run finished by itself first", "run-1", "completed"],
    ["the run failed first", "run-1", "failed"],
    ["no run was there to stop", null, null],
  ] as const)("says only Sent now. when %s", async (_, run, end) => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("1", "Also update the README.")],
          onSendNow: vi.fn(() => Promise.resolve(run)),
          runEnd: () => end,
        })}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop and send now" }));
    expect(await screen.findByRole("status")).toHaveTextContent(/^Sent now\.$/);
    expect(document.body).not.toHaveTextContent("Stopped the agent");
  });

  it("says nothing until the page knows how the run ended", async () => {
    let end: "running" | "cancelled" = "running";
    const props = {
      ...defaults,
      held: holding({
        held: [waiting("1", "Also update the README.")],
        runEnd: () => end,
      }),
    };
    const { rerender } = render(<Composer {...props} />);
    fireEvent.click(screen.getByRole("button", { name: "Stop and send now" }));
    await act(() => Promise.resolve());
    expect(screen.queryByRole("status")).toBeNull();
    end = "cancelled";
    rerender(
      <Composer {...props} run={idle} held={{ ...props.held, held: [] }} />,
    );
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Stopped the agent and sent your waiting messages as one. What it had done is kept.",
    );
  });

  it("says Sent now., and that the edit is still in the box, when an edited message went without a stop", async () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("1", "Also update the READNE.")],
          runEnd: () => "completed",
        })}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the READNE." }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop and send now" }));
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Sent now. Your edit is still in the box.",
    );
  });

  it("says nothing of its own when the stop failed: the page says it as for Send now", async () => {
    // Not done: Send now answers false, as its type says.
    const onSendNow = vi.fn((): Promise<false> => Promise.resolve(false));
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("1", "Also update the README.")],
          onSendNow,
        })}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop and send now" }));
    await act(() => Promise.resolve());
    expect(document.body).not.toHaveTextContent("Stopped the agent");
  });
});

describe("WEB-U-650 an edit that is left, or overtaken by the agent, loses no message and sends nothing twice", () => {
  it("leaves the message waiting, unmarked, after a reload; the edit isn't kept", () => {
    const props = {
      ...defaults,
      held: holding({ held: [waiting("1", "Also update the README.")] }),
    };
    const { unmount } = render(<Composer {...props} />);
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the README." }),
    );
    fireEvent.change(box(), { target: { value: "Also the README, please." } });
    unmount();
    render(<Composer {...props} />);
    const [item] = within(list()).getAllByRole("listitem");
    expect(item).toHaveTextContent(/^Also update the README\.$/);
    expect(box()).toHaveValue("");
  });

  it("says the agent already got the first version when the run ended first, and sends the edit only when asked again", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const onReplace = vi.fn(() => Promise.resolve("sent" as const));
    const props = {
      ...defaults,
      onSend,
      held: holding({
        held: [waiting("1", "Also update the READNE.")],
        onReplace,
      }),
    };
    const { rerender } = render(<Composer {...props} />);
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the READNE." }),
    );
    fireEvent.change(box(), { target: { value: "Also update the README." } });
    // The run ends: the message goes as written and leaves the block; the box keeps the edit.
    rerender(
      <Composer {...props} run={idle} held={{ ...props.held, held: [] }} />,
    );
    expect(
      screen.queryByRole("region", { name: "Waiting to send" }),
    ).toBeNull();
    expect(box()).toHaveValue("Also update the README.");
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(await screen.findByRole("status")).toHaveTextContent(
      "The agent already got the first version. Send this as a new message, or leave it.",
    );
    expect(onReplace).toHaveBeenCalledExactlyOnceWith("1");
    expect(onSend).not.toHaveBeenCalled();
    expect(box()).toHaveValue("Also update the README.");
    // Asked again, it is a new message.
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledExactlyOnceWith("Also update the README."),
    );
    expect(onReplace).toHaveBeenCalledOnce();
  });

  it("keeps the edit as an ordinary draft when its message is removed with ✕", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const onReplace = vi.fn(() => Promise.resolve("removed" as const));
    const onCancel = vi.fn();
    const props = {
      ...defaults,
      onSend,
      held: holding({
        held: [waiting("1", "Also update the README.")],
        onReplace,
        onCancel,
      }),
    };
    const { rerender } = render(<Composer {...props} />);
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the README." }),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Remove: Also update the README." }),
    );
    expect(onCancel).toHaveBeenCalledExactlyOnceWith("1");
    rerender(<Composer {...props} held={{ ...props.held, held: [] }} />);
    expect(box()).toHaveValue("Also update the README.");
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledExactlyOnceWith("Also update the README."),
    );
    expect(onReplace).not.toHaveBeenCalled();
  });

  it("keeps the edit in the box when the waiting message is removed and the send then fails (WEB-U-001)", async () => {
    const onSend = vi.fn(() => Promise.resolve(false));
    render(
      <Composer
        {...defaults}
        onSend={onSend}
        held={holding({ held: [waiting("1", "Also update the READNE.")] })}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the READNE." }),
    );
    fireEvent.change(box(), { target: { value: "Also update the README." } });
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(onSend).toHaveBeenCalledOnce());
    await waitFor(() => expect(box()).toHaveValue("Also update the README."));
  });

  it("keeps the edit in the box, and sends nothing, when the remove fails", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const onReplace = vi.fn(() => Promise.resolve("failed" as const));
    render(
      <Composer
        {...defaults}
        onSend={onSend}
        held={holding({
          held: [waiting("1", "Also update the READNE.")],
          onReplace,
        })}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the READNE." }),
    );
    fireEvent.change(box(), { target: { value: "Also update the README." } });
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(onReplace).toHaveBeenCalledOnce());
    await act(() => Promise.resolve());
    expect(onSend).not.toHaveBeenCalled();
    expect(box()).toHaveValue("Also update the README.");
  });
});

describe("WEB-U-563 Stop and send now on the waiting messages", () => {
  const running: Transcript["run"] = { id: "run-1", status: "running" };
  const me = { id: "u-me", email: "me@example.invalid" };
  const other = { id: "u-other", email: "colleague@example.invalid" };
  const waiting = (
    id: string,
    text: string,
    author = me,
    state: QueuedMessage["state"] = "held",
  ): QueuedMessage => ({
    id,
    text,
    attachments: [],
    author,
    created_at: "2026-12-01T06:00:00Z",
    state,
    ...(state === "dropped" ? { reason: "run_cancelled" as const } : {}),
  });
  const held = (overrides: Partial<HeldMessages> = {}): HeldMessages => ({
    held: [],
    dropped: [],
    me: me.id,
    canCancel: (value) => value.author.id === me.id,
    notice: null,
    onCancel: vi.fn(),
    onSendAgain: vi.fn(),
    onSendNow: vi.fn(),
    ...overrides,
  });

  it("offers one Stop and send now for the block when the person may cancel one of its messages, and asks for it once", () => {
    const onSendNow = vi.fn();
    render(
      <Composer
        {...idleDefaults}
        run={running}
        held={held({
          held: [
            waiting("1", "Skip that step."),
            waiting("2", "Add the licence.", other),
          ],
          onSendNow,
        })}
      />,
    );
    const block = screen.getByRole("region", { name: "Waiting to send" });
    const [mine, theirs] = within(
      screen.getByRole("list", { name: "Messages waiting for the agent" }),
    ).getAllByRole("listitem");
    expect(within(theirs as HTMLElement).queryByRole("button")).toBeNull();
    // One for the block, none on a message.
    expect(
      within(mine as HTMLElement).queryByRole("button", { name: /send now/i }),
    ).toBeNull();
    const now = within(block).getByRole("button", {
      name: "Stop and send now",
    });
    expect(screen.getAllByRole("button", { name: /send now/i })).toHaveLength(
      1,
    );
    expect(now).toBeEnabled();
    fireEvent.click(now);
    expect(onSendNow).toHaveBeenCalledOnce();
    // Beside each message's ✕, which still removes that one alone.
    expect(
      within(mine as HTMLElement).getByRole("button", {
        name: "Remove: Skip that step.",
      }),
    ).toBeVisible();
  });

  // The Product Owner's call of 19 Dec 2026: no capability lost. Send now stood on a watcher's or another task's waiting
  // turn too; Stop and send now stays there when no message of the person's waits.
  it.each([
    ["a watcher's", { kind: "watcher" as const, watcher: "w1" }],
    [
      "another task's",
      {
        kind: "task" as const,
        task: "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a71",
        title: "Invoices",
        hop: 1,
      },
    ],
  ])("is offered for %s turn waiting alone, and asks once", (_, origin) => {
    const onSendNow = vi.fn();
    render(
      <Composer
        {...idleDefaults}
        run={running}
        held={held({
          held: [{ ...waiting("1", "printed"), origin }],
          onSendNow,
        })}
      />,
    );
    expect(
      screen.queryByRole("region", { name: "Waiting to send" }),
    ).toBeNull();
    const now = screen.getByRole("button", { name: "Stop and send now" });
    fireEvent.click(now);
    expect(onSendNow).toHaveBeenCalledOnce();
  });

  // The Product Owner's call of 19 Dec 2026: with none of the person's messages waiting, the line doesn't speak of
  // "your waiting messages"; with nothing stopped it is "Sent now." as everywhere.
  it.each([
    ["cancelled", "Stopped the agent; what was waiting goes to it now."],
    ["completed", "Sent now."],
  ] as const)(
    "says what happened to a turn waiting alone when its run ended %s",
    async (end, line) => {
      render(
        <Composer
          {...idleDefaults}
          run={running}
          held={held({
            held: [
              {
                ...waiting("1", "printed"),
                origin: { kind: "watcher", watcher: "w1" },
              },
            ],
            onSendNow: vi.fn(() => Promise.resolve("run-1")),
            runEnd: () => end,
          })}
        />,
      );
      fireEvent.click(
        screen.getByRole("button", { name: "Stop and send now" }),
      );
      expect(await screen.findByRole("status")).toHaveTextContent(
        new RegExp(`^${line.replace(/[.;]/g, "\\$&")}$`),
      );
      expect(document.body).not.toHaveTextContent("your waiting messages");
    },
  );

  // WEB-U-273 (decided on 15 Dec 2026): pressed from the keyboard, Stop and send now keeps the focus while the stop it asked for
  // is on its way, instead of a native disabled that drops it to the page.
  it("keeps the focus while the stop it asked for is on its way", () => {
    const onSendNow = vi.fn();
    const props = {
      ...idleDefaults,
      run: running,
      held: held({ held: [waiting("1", "Skip that step.")], onSendNow }),
    };
    const { rerender } = render(<Composer {...props} />);
    const now = screen.getByRole("button", { name: "Stop and send now" });
    now.focus();
    fireEvent.click(now);
    rerender(<Composer {...props} cancelling />);
    expect(now).toHaveFocus();
    expect(now).not.toBeDisabled();
    expect(now).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(now);
    expect(onSendNow).toHaveBeenCalledOnce();
    // The window losing the focus isn't moving away; the person moving away is.
    const away = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    fireEvent.blur(now);
    away.mockRestore();
    rerender(<Composer {...props} cancelling />);
    expect(now).toHaveAttribute("aria-disabled", "true");
    fireEvent.blur(now);
    expect(now).toBeDisabled();
    expect(now).not.toHaveAttribute("aria-disabled");
  });

  it("hands the focus to the box, in its kept form, when the stop starts the task again", () => {
    const props = {
      ...idleDefaults,
      run: running,
      held: held({ held: [waiting("1", "Skip that step.")] }),
    };
    const { rerender } = render(<Composer {...props} />);
    const now = screen.getByRole("button", { name: "Stop and send now" });
    now.focus();
    rerender(<Composer {...props} cancelling />);
    expect(now).toHaveFocus();
    // Stopped, the held message goes out as the next turn, which waits for a slot: the box would be disabled.
    rerender(<Composer {...props} run={{ id: "run-2", status: "queued" }} />);
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
    const box = screen.getByRole("textbox", { name: "Message" });
    expect(box).toHaveFocus();
    expect(box).not.toBeDisabled();
    expect(box).toHaveAttribute("aria-disabled", "true");
    expect(box).toHaveAttribute("readonly");
  });

  it("doesn't put the focus in the box on a touch screen, where it would open the keyboard", () => {
    vi.stubGlobal(
      "matchMedia",
      (query: string) =>
        ({
          matches: query === "(pointer: coarse)",
          media: query,
          addEventListener: () => undefined,
          removeEventListener: () => undefined,
        }) as unknown as MediaQueryList,
    );
    try {
      const props = {
        ...idleDefaults,
        run: running,
        held: held({ held: [waiting("1", "Skip that step.")] }),
      };
      const { rerender } = render(<Composer {...props} />);
      screen.getByRole("button", { name: "Stop and send now" }).focus();
      rerender(<Composer {...props} run={{ id: null, status: "idle" }} />);
      expect(
        screen.getByRole("textbox", { name: "Message" }),
      ).not.toHaveFocus();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("is disabled while a stop is on its way", () => {
    render(
      <Composer
        {...idleDefaults}
        run={running}
        cancelling
        held={held({ held: [waiting("1", "Skip that step.")] })}
      />,
    );
    expect(
      screen.getByRole("button", { name: "Stop and send now" }),
    ).toBeDisabled();
  });

  it("isn't offered with no run going, during a take over, when the person may cancel none, or for a dropped message", () => {
    const { rerender } = render(
      <Composer
        {...idleDefaults}
        held={held({ held: [waiting("1", "Skip that step.")] })}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
    rerender(
      <Composer
        {...idleDefaults}
        run={running}
        held={held({
          held: [waiting("1", "Skip that step.")],
          untilHandBack: true,
        })}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
    rerender(
      <Composer
        {...idleDefaults}
        run={running}
        held={held({ held: [waiting("2", "Add the licence.", other)] })}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
    rerender(
      <Composer
        {...idleDefaults}
        run={running}
        held={held({
          dropped: [waiting("3", "Never mind.", me, "dropped")],
        })}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Send again" })).toBeVisible();
  });
});
