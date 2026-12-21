import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { Attachments } from "../files/use-attachments";
import en from "../i18n/locales/en.json";
import type { QueuedMessage } from "../protocol/generated/api";

import { Composer, type HeldMessages } from "./Composer";
import type { Transcript } from "./types";

const idle: Transcript["run"] = { id: null, status: "idle" };
const defaults = {
  run: idle,
  sandbox: "ready" as const,
  sending: false,
  cancelling: false,
  onSend: vi.fn(() => Promise.resolve(true)),
  onStop: vi.fn(() => Promise.resolve()),
};

describe("WEB-U-001 composer states", () => {
  it("sends Enter once, preserves Shift+Enter and composition, and clears on send", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(<Composer {...defaults} onSend={onSend} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    // One row at rest (§7 Composer, decided on 9 Nov 2026).
    expect(input).toHaveAttribute("rows", "1");
    fireEvent.change(input, { target: { value: "Inspect the workspace" } });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(onSend).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(input).toHaveValue(""));
    expect(onSend).toHaveBeenCalledExactlyOnceWith("Inspect the workspace");
  });

  it("keeps the draft after a rejected action and rejects blank messages", async () => {
    const onSend = vi.fn(() => Promise.resolve(false));
    render(<Composer {...defaults} onSend={onSend} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    fireEvent.change(input, { target: { value: "Keep this draft" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSend).toHaveBeenCalledOnce());
    // The draft comes back once the refused send settles, after the call itself: wait for that outcome, not the call.
    expect(await screen.findByDisplayValue("Keep this draft")).toBe(input);
  });

  it.each([
    {
      sending: false,
      sandbox: "creating" as const,
      run: idle,
      reason: "Starting…",
    },
    {
      sending: false,
      sandbox: "ready" as const,
      run: { id: null, status: "queued" as const },
      reason: "You can reply once it starts.",
    },
    // A wait for a free desktop says when one frees, which the header's "Waiting…" leaves out (a pass over the pages
    // before 17.0).
    {
      sending: false,
      sandbox: "queued" as const,
      run: idle,
      queue: { ahead: 0, reason: "desktop_sessions" as const },
      reason:
        "Other tasks are using every desktop; one frees soon after another task finishes. You can reply once it starts.",
    },
    {
      sending: false,
      sandbox: "ready" as const,
      run: { id: "run-example", status: "running" as const },
      reason: "The agent is working. Stop it to send a new message.",
    },
  ])("explains why input is disabled: $reason", ({ reason, ...state }) => {
    render(<Composer {...defaults} {...state} />);
    expect(screen.getByRole("textbox", { name: "Message" })).toBeDisabled();
    expect(screen.getByText(reason)).toBeVisible();
    const name =
      state.run.status === "running"
        ? "Stop"
        : state.sending
          ? "Sending"
          : "Send";
    expect(screen.getByRole("button", { name })).toHaveAttribute(
      "type",
      name === "Stop" ? "button" : "submit",
    );
  });

  it("clears immediately during delivery, restores on failure and uses only the button for Sending", async () => {
    let complete: ((success: boolean) => void) | undefined;
    const onSend = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          complete = resolve;
        }),
    );
    const { rerender } = render(<Composer {...defaults} onSend={onSend} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(input, { target: { value: "One copy while sending" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input).toHaveValue("");
    rerender(<Composer {...defaults} onSend={onSend} sending />);
    expect(input).toBeDisabled();
    // The draft is gone, so the button is disabled outright rather than busy.
    expect(screen.getByRole("button", { name: "Sending" })).toBeDisabled();
    expect(screen.queryByText("Sending your message…")).toBeNull();
    complete?.(false);
    await waitFor(() => expect(input).toHaveValue("One copy while sending"));
  });

  // Send and Stop are one button, so the second click of a double-click on Send must not stop the run it just started.
  // Only that second click is ignored (the browser counts it): a deliberate click on Stop, however soon, stops
  // (WEB-E2E-004 clicks Stop as soon as the run shows Working…).
  it("ignores the second click of a double-click on Send, never a deliberate Stop", () => {
    const onStop = vi.fn(() => Promise.resolve());
    const { rerender } = render(<Composer {...defaults} onStop={onStop} />);
    rerender(
      <Composer
        {...defaults}
        onStop={onStop}
        run={{ id: "run-example", status: "running" }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop" }), {
      detail: 2,
    });
    expect(onStop).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }), {
      detail: 1,
    });
    expect(onStop).toHaveBeenCalledOnce();
  });

  // Since c9 (WEB-U-001): Stop acts at once, as in the familiar chat apps; the work so far is kept, so there is nothing to confirm.
  it("offers Stop only for an active run, stops at once, and prevents repeated cancel while pending", () => {
    const onStop = vi.fn(() => Promise.resolve());
    const { rerender } = render(
      <Composer
        {...defaults}
        onStop={onStop}
        run={{ id: "run-example", status: "running" }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(onStop).toHaveBeenCalledOnce();
    expect(screen.queryByRole("dialog")).toBeNull();
    rerender(
      <Composer
        {...defaults}
        cancelling
        run={{ id: "run-example", status: "running" }}
      />,
    );
    expect(screen.getByRole("button", { name: /Stop/ })).toBeDisabled();
    rerender(<Composer {...defaults} />);
    expect(
      screen.queryByRole("button", { name: "Stop" }),
    ).not.toBeInTheDocument();
  });
});

describe("WEB-U-017 composer card controls", () => {
  it("keeps a single named control inside the card through empty, typing, sending and running", () => {
    const { rerender } = render(<Composer {...defaults} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    const card = input.closest(".composer-card");
    expect(card).not.toBeNull();
    expect(
      screen.getByRole("button", { name: "Send" }).closest(".composer-card"),
    ).toBe(card);
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    // The keyboard hint is never a line under the card: the placeholder holds it while it's wanted (WEB-U-431).
    expect(screen.queryByText(en.messages["composer.hint"])).toBeNull();
    fireEvent.change(input, { target: { value: "Please inspect this" } });
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
    rerender(<Composer {...defaults} sending />);
    // With a draft, Sending is busy: it keeps its focus but refuses a second send (WEB-U-007).
    const sendingButton = screen.getByRole("button", { name: "Sending" });
    expect(sendingButton).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(sendingButton);
    expect(defaults.onSend).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    rerender(
      <Composer {...defaults} run={{ id: "run-example", status: "running" }} />,
    );
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  });
});

// GW-I-129: while the agent works, a message can be written and sent; the gateway holds it until the run
// ends, and the composer lists what waits, what was dropped, and who may cancel it.
describe("WEB-U-079 send after this", () => {
  const running: Transcript["run"] = { id: "run-1", status: "running" };
  const me = { id: "u-me", email: "me@example.invalid" };
  const other = { id: "u-other", email: "colleague@example.invalid" };
  const message = (
    id: string,
    text: string,
    state: QueuedMessage["state"],
    author = me,
    reason?: QueuedMessage["reason"],
  ): QueuedMessage => ({
    id,
    text,
    attachments: [],
    author,
    created_at: "2026-09-29T06:00:00Z",
    state,
    ...(reason ? { reason } : {}),
  });
  const held = (overrides: Partial<HeldMessages> = {}): HeldMessages => ({
    held: [],
    dropped: [],
    me: me.id,
    canCancel: (value) => value.author.id === me.id,
    notice: null,
    onCancel: vi.fn(),
    onSendAgain: vi.fn(),
    ...overrides,
  });

  it("keeps the box usable while the agent works and sends with Send after this or Enter", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(
      <Composer {...defaults} run={running} onSend={onSend} held={held()} />,
    );
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(input).toBeEnabled();
    expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Send after this" }),
    ).toBeNull();
    fireEvent.change(input, { target: { value: "Also update the README." } });
    fireEvent.click(screen.getByRole("button", { name: "Send after this" }));
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledExactlyOnceWith("Also update the README."),
    );
    expect(input).toHaveValue("");
    fireEvent.change(input, { target: { value: "And the changelog." } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(onSend).toHaveBeenLastCalledWith("And the changelog."),
    );
  });

  it("lists held messages; only their author or the task's owner may cancel them", () => {
    const onCancel = vi.fn();
    render(
      <Composer
        {...defaults}
        run={running}
        held={held({
          held: [
            message("1", "Also update the README.", "held"),
            message("2", "Add the licence.", "held", other),
          ],
          onCancel,
        })}
      />,
    );
    const list = screen.getByRole("list", {
      name: "Messages waiting for the agent",
    });
    const [mine, theirs] = within(list).getAllByRole("listitem");
    expect(mine).toHaveTextContent(
      "Sends when the agent finishes: Also update the README.",
    );
    expect(theirs).toHaveTextContent(
      "From colleague@example.invalid, sends when the agent finishes: Add the licence.",
    );
    // WEB-E2E-177: another person's message keeps its own words apart in the sentence.
    expect(theirs?.querySelector(".composer-queued-text")).toHaveTextContent(
      /^Add the licence\.$/,
    );
    expect(within(theirs as HTMLElement).queryByRole("button")).toBeNull();
    fireEvent.click(
      within(mine as HTMLElement).getByRole("button", { name: "Cancel" }),
    );
    expect(onCancel).toHaveBeenCalledExactlyOnceWith("1");
  });

  // WEB-U-306 (ADR-0039 §6): while the desktop is taken over, the gateway holds every message until the hand-back, and no agent is
  // working, so the held line says when it really goes.
  it("says a held message sends at the hand-back while the desktop is taken over", () => {
    render(
      <Composer
        {...defaults}
        held={held({
          held: [
            message("1", "I've signed in; carry on.", "held"),
            message("2", "Add the licence.", "held", other),
          ],
          untilHandBack: true,
        })}
      />,
    );
    const [mine, theirs] = within(
      screen.getByRole("list", { name: "Messages waiting for the agent" }),
    ).getAllByRole("listitem");
    expect(mine).toHaveTextContent(
      "Sends when you hand back the desktop: I've signed in; carry on.",
    );
    expect(theirs).toHaveTextContent(
      "From colleague@example.invalid, sends when the desktop is handed back: Add the licence.",
    );
  });

  it("says why a dropped message wasn't sent, and offers Send again and Dismiss", () => {
    const onCancel = vi.fn();
    const onSendAgain = vi.fn();
    const stopped = message(
      "3",
      "Run it again.",
      "dropped",
      me,
      "run_cancelled",
    );
    render(
      <Composer
        {...defaults}
        held={held({
          dropped: [
            stopped,
            message("4", "Check the logs.", "dropped", other, "run_failed"),
          ],
          onCancel,
          onSendAgain,
        })}
      />,
    );
    const [first, second] = screen.getAllByRole("listitem");
    expect(first).toHaveTextContent(
      "Not sent, because the run was stopped: Run it again.",
    );
    expect(second).toHaveTextContent(
      "Not sent, because the run failed: Check the logs.",
    );
    fireEvent.click(
      within(first as HTMLElement).getByRole("button", { name: "Send again" }),
    );
    expect(onSendAgain).toHaveBeenCalledExactlyOnceWith(stopped);
    fireEvent.click(
      within(first as HTMLElement).getByRole("button", { name: "Dismiss" }),
    );
    expect(onCancel).toHaveBeenCalledExactlyOnceWith("3");
    // Someone else's dropped message can be sent again, but only they or the owner dismiss it.
    expect(
      within(second as HTMLElement).queryByRole("button", { name: "Dismiss" }),
    ).toBeNull();
  });

  // WEB-U-471: a first start that failed drops the message with the start's reason (GW-I-322); the composer says so
  // in its own words and offers Send again, as for a run that failed.
  it("says when the environment couldn't start for a dropped message", () => {
    const onSendAgain = vi.fn();
    const notStarted = message(
      "5",
      "Start the work.",
      "dropped",
      me,
      "sandbox_failed",
    );
    render(
      <Composer
        {...defaults}
        held={held({
          dropped: [
            notStarted,
            message(
              "6",
              "Open the file.",
              "dropped",
              other,
              "runtime_start_failed",
            ),
            message(
              "7",
              "Ask the model.",
              "dropped",
              other,
              "decision_engine_unavailable",
            ),
          ],
          onSendAgain,
        })}
      />,
    );
    const items = screen.getAllByRole("listitem");
    expect(items[0]).toHaveTextContent(
      "Not sent, because the environment couldn't start: Start the work.",
    );
    expect(items[1]).toHaveTextContent(
      "Not sent, because the environment couldn't start: Open the file.",
    );
    expect(items[2]).toHaveTextContent(
      "Not sent, because the environment couldn't start: Ask the model.",
    );
    fireEvent.click(
      within(items[0] as HTMLElement).getByRole("button", {
        name: "Send again",
      }),
    );
    expect(onSendAgain).toHaveBeenCalledExactlyOnceWith(notStarted);
  });

  it("says when a Cancel lost the race to the turn going out", () => {
    render(
      <Composer
        {...defaults}
        held={held({ notice: "It was already sent." })}
      />,
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      "It was already sent.",
    );
  });
});

// A screen review before 17.0: a phone was told "Enter to send · Shift+Enter for a new line", which a touch keyboard
// can't do. With a coarse pointer the hint isn't shown, and the field isn't described by it.
describe("WEB-U-154 no keyboard hint on a touch screen", () => {
  it("leaves the hint out where the pointer is a finger", () => {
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
      // Not even in the placeholder of a person with no tasks yet (WEB-U-431).
      render(<Composer {...defaults} keyHint />);
      expect(screen.queryByText(/Shift\+Enter/)).toBeNull();
      expect(screen.getByRole("textbox", { name: "Message" })).toHaveAttribute(
        "placeholder",
        en.messages["composer.placeholderReply"],
      );
      expect(
        screen.getByRole("textbox", { name: "Message" }),
      ).not.toHaveAttribute("aria-describedby");
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

// WEB-U-273 (decided on 15 Dec 2026): a chip's remove button focused while the message is sent goes once the chips are
// cleared, and the box is still natively disabled then (the message waits for the transcript): the composer puts the
// box in its kept form before giving it the focus.
describe("WEB-U-273 a focused chip that goes hands the focus to the box", () => {
  const chip = {
    key: "k-1",
    name: "notes.txt",
    size: 120,
    status: "done" as const,
    loaded: 120,
    path: "uploads/notes.txt",
    error: null,
    preview: null,
  };
  const files = (items: (typeof chip)[]) =>
    ({
      items,
      add: vi.fn(),
      remove: vi.fn(),
      clear: vi.fn(),
      limit: 1000,
    }) as unknown as Attachments;

  it("keeps the box focused, read-only and aria-disabled while the message is still sent", () => {
    const { rerender } = render(
      <Composer {...defaults} attachments={files([chip])} />,
    );
    const remove = screen.getByRole("button", { name: /notes\.txt/ });
    remove.focus();
    rerender(<Composer {...defaults} attachments={files([chip])} sending />);
    expect(remove).toHaveFocus();
    rerender(<Composer {...defaults} attachments={files([])} sending />);
    const box = screen.getByRole("textbox", { name: "Message" });
    expect(box).toHaveFocus();
    expect(box).not.toBeDisabled();
    expect(box).toHaveAttribute("aria-disabled", "true");
    expect(box).toHaveAttribute("readonly");
    // Sent: it takes text again.
    rerender(<Composer {...defaults} attachments={files([])} />);
    expect(box).toHaveFocus();
    expect(box).not.toHaveAttribute("aria-disabled");
  });

  it("leaves the focus where the person moved it when the chips clear while the message is sent", () => {
    const page = (items: (typeof chip)[]) => (
      <>
        <Composer {...defaults} attachments={files(items)} sending />
        <button type="button">Elsewhere</button>
      </>
    );
    const { rerender } = render(page([chip]));
    screen.getByRole("button", { name: "Elsewhere" }).focus();
    rerender(page([]));
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
    expect(screen.getByRole("textbox", { name: "Message" })).not.toHaveFocus();
  });

  // TEST: WEB-U-588
  it("WEB-U-588 gives the box the focus when the person removes the last chip", () => {
    const { rerender } = render(
      <Composer {...defaults} attachments={files([chip])} />,
    );
    const remove = screen.getByRole("button", { name: /notes\.txt/ });
    remove.focus();
    fireEvent.click(remove);
    rerender(<Composer {...defaults} attachments={files([])} />);
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveFocus();
  });
});

// WEB-U-273: Stop pressed with the keyboard became natively disabled while the stop was sent, then an empty Send, so
// the focus fell to the page. While the button has the focus it stays focusable and says it's unavailable; activating
// it then does nothing. Not focused, it is disabled as before.
describe("WEB-U-273 Send and Stop keep the keyboard's focus", () => {
  it("keeps the focus through the stop and the empty Send after it", () => {
    const onStop = vi.fn(() => Promise.resolve());
    const onSend = vi.fn();
    const running = { id: "run-example", status: "running" } as const;
    const { rerender } = render(
      <Composer {...defaults} onStop={onStop} onSend={onSend} run={running} />,
    );
    const button = screen.getByRole("button", { name: "Stop" });
    button.focus();
    fireEvent.click(button);
    expect(onStop).toHaveBeenCalledOnce();
    rerender(
      <Composer
        {...defaults}
        onStop={onStop}
        onSend={onSend}
        run={running}
        cancelling
      />,
    );
    expect(button).toHaveFocus();
    expect(button).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(button);
    expect(onStop).toHaveBeenCalledOnce();
    rerender(<Composer {...defaults} onStop={onStop} onSend={onSend} />);
    const send = screen.getByRole("button", { name: "Send" });
    expect(send).toBe(button);
    expect(send).toHaveFocus();
    expect(send).toHaveAttribute("aria-disabled", "true");
    expect(send).not.toBeDisabled();
    fireEvent.click(send);
    expect(onSend).not.toHaveBeenCalled();
    // Once the focus moves on, an empty Send is disabled as before.
    fireEvent.blur(send);
    expect(send).toBeDisabled();
  });

  it("keeps the focus when the window loses it", () => {
    const onStop = vi.fn(() => Promise.resolve());
    const running = { id: "run-example", status: "running" } as const;
    const { rerender } = render(
      <Composer {...defaults} onStop={onStop} run={running} />,
    );
    const button = screen.getByRole("button", { name: "Stop" });
    button.focus();
    const away = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    fireEvent.blur(button);
    rerender(
      <Composer {...defaults} onStop={onStop} run={running} cancelling />,
    );
    expect(button).not.toBeDisabled();
    expect(button).toHaveAttribute("aria-disabled", "true");
    away.mockRestore();
  });
});

// WEB-U-579: a message sent from the box while the agent works natively disabled the box while it was sent, so the focus
// fell to the page and the person couldn't type on (the owner's rule, 14 Dec 2026: keep the focus unless the person
// moves away). While the box has the focus it stays focusable, read-only and says it's unavailable; not focused, it is
// disabled as before.
describe("WEB-U-579 the box keeps the keyboard's focus while a message is sent or it waits", () => {
  const running: Transcript["run"] = { id: "run-1", status: "running" };
  const held: HeldMessages = {
    held: [],
    dropped: [],
    me: "u-me",
    canCancel: () => true,
    notice: null,
    onCancel: vi.fn(),
    onSendAgain: vi.fn(),
  };

  it("keeps the focus through the send, then takes typing again", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const props = { ...defaults, run: running, onSend, held };
    const { rerender } = render(<Composer {...props} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    input.focus();
    fireEvent.change(input, { target: { value: "Also list the tests." } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(onSend).toHaveBeenCalledExactlyOnceWith("Also list the tests."),
    );
    rerender(<Composer {...props} sending />);
    expect(input).toHaveFocus();
    expect(input).not.toBeDisabled();
    expect(input).toHaveAttribute("readonly");
    expect(input).toHaveAttribute("aria-disabled", "true");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSend).toHaveBeenCalledOnce();
    rerender(<Composer {...props} />);
    expect(input).toHaveFocus();
    expect(input).not.toHaveAttribute("readonly");
    expect(input).not.toHaveAttribute("aria-disabled");
    fireEvent.change(input, { target: { value: "And the README." } });
    expect(input).toHaveValue("And the README.");
  });

  it("keeps it when the window loses the focus meanwhile, and gives it back", () => {
    const { rerender } = render(
      <Composer {...defaults} run={running} held={held} />,
    );
    const input = screen.getByRole("textbox", { name: "Message" });
    input.focus();
    rerender(<Composer {...defaults} run={running} held={held} sending />);
    const away = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    try {
      fireEvent.blur(input);
      expect(input).not.toBeDisabled();
      expect(input).toHaveAttribute("readonly");
    } finally {
      away.mockRestore();
    }
  });

  it("takes the focus back from Send after this", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    render(
      <Composer {...defaults} run={running} held={held} onSend={onSend} />,
    );
    const input = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(input, { target: { value: "Also list the tests." } });
    const after = screen.getByRole("button", { name: "Send after this" });
    after.focus();
    fireEvent.click(after);
    await waitFor(() => expect(onSend).toHaveBeenCalledOnce());
    expect(input).toHaveFocus();
  });

  // Every waiting state keeps a focused box focused too (decided on 15 Dec 2026, by the same rule): queued for a slot,
  // starting, and a run with no held messages. The reason stays the box's description, as before.
  const waits: [
    string,
    Partial<Parameters<typeof Composer>[0]>,
    keyof typeof en.messages,
  ][] = [
    [
      "queued for a slot",
      { run: { id: "run-1", status: "queued" } },
      "composer.replyOnceStarted",
    ],
    ["starting", { sandbox: "creating" }, "composer.starting"],
    ["working with no held messages", { run: running }, "composer.running"],
  ];
  for (const [state, wait, key] of waits) {
    it(`keeps a focused box focused while ${state}, read-only and saying why`, () => {
      const onSend = vi.fn(() => Promise.resolve(true));
      const { rerender } = render(<Composer {...defaults} onSend={onSend} />);
      const input = screen.getByRole("textbox", { name: "Message" });
      input.focus();
      fireEvent.change(input, { target: { value: "Also list the tests." } });
      rerender(<Composer {...defaults} onSend={onSend} {...wait} />);
      expect(input).toHaveFocus();
      expect(input).not.toBeDisabled();
      expect(input).toHaveAttribute("readonly");
      expect(input).toHaveAttribute("aria-disabled", "true");
      expect(input).toHaveAccessibleDescription(en.messages[key]);
      fireEvent.keyDown(input, { key: "Enter" });
      expect(onSend).not.toHaveBeenCalled();
      rerender(<Composer {...defaults} onSend={onSend} />);
      expect(input).toHaveFocus();
      expect(input).not.toHaveAttribute("readonly");
      expect(input).not.toHaveAttribute("aria-disabled");
    });

    it(`disables a box that isn't focused while ${state}, as before`, () => {
      render(<Composer {...defaults} {...wait} />);
      const input = screen.getByRole("textbox", { name: "Message" });
      expect(input).toBeDisabled();
      expect(input).not.toHaveAttribute("aria-disabled");
      expect(input).toHaveAccessibleDescription(en.messages[key]);
    });

    it(`keeps it while ${state} when the window loses the focus, and disables it once the person moves away`, () => {
      const { rerender } = render(<Composer {...defaults} />);
      const input = screen.getByRole("textbox", { name: "Message" });
      input.focus();
      rerender(<Composer {...defaults} {...wait} />);
      const away = vi.spyOn(document, "hasFocus").mockReturnValue(false);
      try {
        fireEvent.blur(input);
        expect(input).not.toBeDisabled();
        expect(input).toHaveAttribute("readonly");
      } finally {
        away.mockRestore();
      }
      fireEvent.blur(input);
      expect(input).toBeDisabled();
      expect(input).not.toHaveAttribute("aria-disabled");
    });
  }

  it("is disabled as before once the focus moves away", () => {
    const { rerender } = render(
      <Composer {...defaults} run={running} held={held} />,
    );
    const input = screen.getByRole("textbox", { name: "Message" });
    input.focus();
    rerender(<Composer {...defaults} run={running} held={held} sending />);
    expect(input).not.toBeDisabled();
    fireEvent.blur(input);
    expect(input).toBeDisabled();
  });
});

// WEB-U-431: the keyboard hint is the placeholder's second line while the person has no tasks yet (New task tells the
// composer so), never a line of its own under the card, and never where the pointer is a finger (WEB-U-154, above).
describe("WEB-U-431 the keyboard hint in the placeholder", () => {
  const hint = en.messages["composer.hint"];
  it("puts it under the placeholder's first line for a person with no tasks yet", () => {
    render(<Composer {...defaults} initial keyHint />);
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(input).toHaveAttribute(
      "placeholder",
      `${en.messages["composer.placeholderNew"]}\n${hint}`,
    );
    expect(screen.queryByText(hint)).toBeNull();
    expect(input).not.toHaveAttribute("aria-describedby");
  });

  it("leaves it out once they have a task", () => {
    render(<Composer {...defaults} initial />);
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveAttribute(
      "placeholder",
      en.messages["composer.placeholderNew"],
    );
    expect(screen.queryByText(hint)).toBeNull();
  });
});

describe("WEB-U-563 Send now on a waiting message", () => {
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

  it("offers Send now on a waiting message the person may cancel, and asks for it once", () => {
    const onSendNow = vi.fn();
    render(
      <Composer
        {...defaults}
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
    const [mine, theirs] = within(
      screen.getByRole("list", { name: "Messages waiting for the agent" }),
    ).getAllByRole("listitem");
    expect(within(theirs as HTMLElement).queryByRole("button")).toBeNull();
    const now = within(mine as HTMLElement).getByRole("button", {
      name: "Send now",
    });
    expect(now).toBeEnabled();
    fireEvent.click(now);
    expect(onSendNow).toHaveBeenCalledOnce();
    // Beside Cancel, which still withdraws the message alone.
    expect(
      within(mine as HTMLElement).getByRole("button", { name: "Cancel" }),
    ).toBeVisible();
  });

  // WEB-U-273 (decided on 15 Dec 2026): pressed from the keyboard, Send now keeps the focus while the stop it asked for
  // is on its way, instead of a native disabled that drops it to the page.
  it("keeps the focus while the stop it asked for is on its way", () => {
    const onSendNow = vi.fn();
    const props = {
      ...defaults,
      run: running,
      held: held({ held: [waiting("1", "Skip that step.")], onSendNow }),
    };
    const { rerender } = render(<Composer {...props} />);
    const now = screen.getByRole("button", { name: "Send now" });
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
      ...defaults,
      run: running,
      held: held({ held: [waiting("1", "Skip that step.")] }),
    };
    const { rerender } = render(<Composer {...props} />);
    const now = screen.getByRole("button", { name: "Send now" });
    now.focus();
    rerender(<Composer {...props} cancelling />);
    expect(now).toHaveFocus();
    // Stopped, the held message goes out as the next turn, which waits for a slot: the box would be disabled.
    rerender(<Composer {...props} run={{ id: "run-2", status: "queued" }} />);
    expect(screen.queryByRole("button", { name: "Send now" })).toBeNull();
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
        ...defaults,
        run: running,
        held: held({ held: [waiting("1", "Skip that step.")] }),
      };
      const { rerender } = render(<Composer {...props} />);
      screen.getByRole("button", { name: "Send now" }).focus();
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
        {...defaults}
        run={running}
        cancelling
        held={held({ held: [waiting("1", "Skip that step.")] })}
      />,
    );
    expect(screen.getByRole("button", { name: "Send now" })).toBeDisabled();
  });

  it("isn't offered with no run going, during a take over, or on a dropped message", () => {
    const { rerender } = render(
      <Composer
        {...defaults}
        held={held({ held: [waiting("1", "Skip that step.")] })}
      />,
    );
    expect(screen.queryByRole("button", { name: "Send now" })).toBeNull();
    rerender(
      <Composer
        {...defaults}
        run={running}
        held={held({
          held: [waiting("1", "Skip that step.")],
          untilHandBack: true,
        })}
      />,
    );
    expect(screen.queryByRole("button", { name: "Send now" })).toBeNull();
    rerender(
      <Composer
        {...defaults}
        run={running}
        held={held({
          dropped: [waiting("2", "Never mind.", me, "dropped")],
        })}
      />,
    );
    expect(screen.queryByRole("button", { name: "Send now" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send again" })).toBeVisible();
  });
});
