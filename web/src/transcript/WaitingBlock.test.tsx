import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import { useT } from "../i18n/I18nProvider";
import {
  idle,
  me,
  other,
  defaults,
  waiting,
  holding,
  files,
  block,
  list,
  box,
} from "../test/waiting";

import { Composer } from "./Composer";
import { emptyTranscript } from "./reducer";
import { useHeldMessages } from "./use-held";

// The waiting block (design note waiting-messages, the Product Owner's approved mock-up of 18 Dec 2026): the messages a
// person sent while the agent works stand in one "Waiting to send" block over the message box, said once, as the one
// message the agent gets; one Stop and send now; ✕ removes one; a click puts one in the box to edit, and it keeps
// waiting until the edit is sent.

afterEach(() => vi.restoreAllMocks());

describe("WEB-U-645 messages waiting for the agent are one block, said once", () => {
  it.each([
    [["Also update the README.", "And the changelog."]],
    [["Also update the README.", "And the changelog.", "Then run the tests."]],
  ])("shows %j as the one message the agent gets", (texts) => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: texts.map((text, index) => waiting(String(index + 1), text)),
        })}
      />,
    );
    const shown = block();
    // Said once: what waits, and that it goes as one message.
    expect(
      within(shown).getAllByText("Waiting to send", { exact: false }),
    ).toHaveLength(1);
    expect(
      within(shown).getAllByText(
        /goes to the agent as one message when it finishes/,
      ),
    ).toHaveLength(1);
    // The messages in the order they go, each in the message style, with nothing else on their lines.
    const items = within(list()).getAllByRole("listitem");
    expect(items.map((item) => item.textContent)).toEqual(texts);
    for (const item of items) expect(item).toHaveClass("waiting-message");
    // One button for the block, and none per message.
    expect(
      screen.getAllByRole("button", { name: "Stop and send now" }),
    ).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Send now" })).toBeNull();
    expect(document.body).not.toHaveTextContent("Sends when");
  });

  it("says whose another person's message is", () => {
    render(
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
    const [, theirs] = within(list()).getAllByRole("listitem");
    expect(theirs).toHaveTextContent(
      "From colleague@example.invalid Add the licence.",
    );
    // Their words stand apart from the line that says whose they are (WEB-E2E-177).
    expect(theirs?.querySelector(".composer-queued-text")).toHaveTextContent(
      /^Add the licence\.$/,
    );
  });

  it("keeps a watcher's and another task's turn on their own lines, under the block", () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [
            waiting("1", "Also update the README."),
            waiting("2", "w1 printed", {
              origin: { kind: "watcher", watcher: "w1" },
            }),
            waiting("3", "Invoices said", {
              origin: {
                kind: "task",
                task: "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a71",
                title: "Invoices",
                hop: 1,
              },
            }),
          ],
        })}
      />,
    );
    expect(
      within(list())
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual(["Also update the README."]);
    const others = within(
      screen.getByRole("list", { name: "Other turns for the agent" }),
    ).getAllByRole("listitem");
    expect(others[0]).toHaveTextContent(
      "Goes to the agent when it finishes: Watcher w1",
    );
    expect(others[1]).toHaveTextContent(
      "Goes to the agent when it finishes: From task Invoices",
    );
    expect(block()).not.toContainElement(others[0] ?? null);
  });

  it("says the messages go when the desktop is handed back, with no Stop and send now, while it is taken over", () => {
    render(
      <Composer
        {...defaults}
        run={idle}
        held={holding({
          held: [
            waiting("1", "I've signed in; carry on."),
            waiting("2", "Add the licence.", { author: other }),
          ],
          untilHandBack: true,
        })}
      />,
    );
    expect(block()).toHaveTextContent(
      "goes as one message when you hand back the desktop",
    );
    expect(block()).not.toHaveTextContent("when it finishes");
    expect(
      screen.queryByRole("button", { name: "Stop and send now" }),
    ).toBeNull();
  });

  it("WEB-U-749 says nothing of when they go while who holds the desktop isn't known, and keeps the sentence's room", () => {
    const at = (untilHandBack: boolean | null) => (
      <Composer
        {...defaults}
        run={idle}
        held={holding({
          held: [waiting("1", "I've signed in; carry on.")],
          untilHandBack,
        })}
      />
    );
    const goes = () => block().querySelector(".waiting-goes");
    const { rerender } = render(at(null));
    expect(goes()).toHaveAttribute("aria-hidden", "true");
    rerender(at(true));
    expect(goes()).not.toHaveAttribute("aria-hidden");
    expect(goes()).toHaveTextContent("when you hand back the desktop");
    rerender(at(false));
    expect(goes()).not.toHaveAttribute("aria-hidden");
    expect(goes()).toHaveTextContent("when it finishes");
  });

  it("keeps a team lead's own words for a held message (WEB-U-402)", () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [
            waiting("1", "Add MySQL."),
            waiting("2", "Skip SQLite.", { author: other }),
          ],
          line: (text, author) =>
            author
              ? `From ${author}, the lead gets this at its next check of the team: ${text}`
              : `The lead gets this at its next check of the team: ${text}`,
        })}
      />,
    );
    const [mine, theirs] = within(list()).getAllByRole("listitem");
    expect(mine).toHaveTextContent(
      "The lead gets this at its next check of the team: Add MySQL.",
    );
    expect(theirs).toHaveTextContent(
      "From colleague@example.invalid, the lead gets this at its next check of the team: Skip SQLite.",
    );
  });

  it("keeps a dropped message's own line, with Send again and Dismiss, and no block for it", () => {
    render(
      <Composer
        {...defaults}
        run={idle}
        held={holding({
          dropped: [waiting("4", "Run it again.", { state: "dropped" })],
        })}
      />,
    );
    expect(
      screen.queryByRole("region", { name: "Waiting to send" }),
    ).toBeNull();
    const [dropped] = within(
      screen.getByRole("list", { name: "Other turns for the agent" }),
    ).getAllByRole("listitem");
    expect(dropped).toHaveTextContent(
      "Not sent, because the run was stopped: Run it again.",
    );
    expect(
      within(dropped as HTMLElement).getByRole("button", {
        name: "Send again",
      }),
    ).toBeVisible();
    expect(
      within(dropped as HTMLElement).getByRole("button", { name: "Dismiss" }),
    ).toBeVisible();
  });

  // The gateway's join (`actions/held.rs`): texts joined with a blank line up to 64 KiB, files counted once up to 32;
  // what doesn't fit goes as the next turn, and a turn no person typed always goes alone.
  it.each([
    [
      "64 KiB of text",
      [
        waiting("1", "a".repeat(40 * 1024)),
        waiting("2", "b".repeat(30 * 1024)),
      ],
      2,
    ],
    [
      "exactly 64 KiB with the blank line",
      [
        waiting("1", "a".repeat(32 * 1024 - 1)),
        waiting("2", "b".repeat(32 * 1024 - 1)),
      ],
      1,
    ],
    [
      "33 files",
      [
        waiting("1", "First", {
          attachments: Array.from({ length: 20 }, (_, n) => `uploads/a${n}`),
        }),
        waiting("2", "Second", {
          attachments: Array.from({ length: 13 }, (_, n) => `uploads/b${n}`),
        }),
      ],
      2,
    ],
    [
      "the same file in both, counted once",
      [
        waiting("1", "First", {
          attachments: Array.from({ length: 20 }, (_, n) => `uploads/a${n}`),
        }),
        waiting("2", "Second", {
          attachments: Array.from({ length: 12 }, (_, n) => `uploads/a${n}`),
        }),
      ],
      1,
    ],
    [
      "a watcher's turn between them",
      [
        waiting("1", "First"),
        waiting("2", "w1 printed", {
          origin: { kind: "watcher", watcher: "w1" },
        }),
        waiting("3", "Second"),
      ],
      2,
    ],
  ])(
    "says how many messages they go as past one turn's limits: %s",
    (_, held, count) => {
      render(<Composer {...defaults} held={holding({ held })} />);
      expect(block()).toHaveTextContent(
        count === 1
          ? "goes to the agent as one message when it finishes"
          : `goes to the agent as ${count} messages when it finishes`,
      );
    },
  );
});

describe("WEB-U-646 ✕ removes one waiting message", () => {
  it("offers ✕, named for its message, only on the messages the person may cancel, and removes that one alone", () => {
    const onCancel = vi.fn();
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [
            waiting("1", "Also update the README."),
            waiting("2", "Add the licence.", { author: other }),
            waiting("3", "And the changelog."),
          ],
          onCancel,
        })}
      />,
    );
    const [first, theirs] = within(list()).getAllByRole("listitem");
    expect(
      within(theirs as HTMLElement).queryByRole("button", { name: /^Remove/ }),
    ).toBeNull();
    fireEvent.click(
      within(first as HTMLElement).getByRole("button", {
        name: "Remove: Also update the README.",
      }),
    );
    expect(onCancel).toHaveBeenCalledExactlyOnceWith("1");
  });

  it("offers the task's owner ✕ on another person's message", () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("2", "Add the licence.", { author: other })],
          canCancel: () => true,
        })}
      />,
    );
    expect(
      screen.getByRole("button", { name: "Remove: Add the licence." }),
    ).toBeVisible();
  });

  /** The page as the task page wires it: the gateway's list through use-held, its remove behind ✕. */
  function Page() {
    const t = useT();
    const held = useHeldMessages("c-1", emptyTranscript(), true);
    return (
      <Composer
        {...defaults}
        held={{
          held: held.held,
          dropped: held.dropped,
          me: me.id,
          canCancel: () => true,
          notice: held.notice ? t(held.notice) : null,
          onCancel: (id) => void held.remove(id),
          onSendAgain: vi.fn(),
          onSendNow: vi.fn(() => Promise.resolve("run-1")),
          onReplace: held.remove,
        }}
      />
    );
  }
  function page(answer: () => Promise<undefined>) {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [
        waiting("1", "Also update the README."),
        waiting("2", "And the changelog."),
        waiting("3", "Then run the tests."),
      ],
    });
    const cancel = vi
      .spyOn(api, "cancelQueuedMessage")
      .mockImplementation(answer);
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    render(
      <QueryClientProvider client={client}>
        <Page />
      </QueryClientProvider>,
    );
    return cancel;
  }
  const texts = () =>
    within(list())
      .getAllByRole("listitem")
      .map((item) => item.textContent);

  it("takes it out of the block at once, the others staying in order", async () => {
    const cancel = page(() => Promise.resolve(undefined));
    await waitFor(() => expect(texts()).toHaveLength(3));
    // The list read again after the cancel still has it until the gateway's own read says otherwise.
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [
        waiting("1", "Also update the README."),
        waiting("3", "Then run the tests."),
      ],
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Remove: And the changelog." }),
    );
    await waitFor(() =>
      expect(texts()).toEqual([
        "Also update the README.",
        "Then run the tests.",
      ]),
    );
    expect(cancel).toHaveBeenCalledExactlyOnceWith("c-1", "2");
  });

  it.each([
    [new ApiError(409, "message_sent", "Sent"), "It was already sent.", "sent"],
    [new ApiError(404, "not_found", "Gone"), null, "gone"],
    [
      new ApiError(503, "unavailable", "Down"),
      "That didn't work. Try again.",
      "held",
    ],
  ] as const)(
    "says what the gateway answered: %s",
    async (error, said, after) => {
      page(() => Promise.reject(error));
      await waitFor(() => expect(texts()).toHaveLength(3));
      // The gateway's list read again after the answer: the message went out, was gone already, or still waits.
      vi.spyOn(api, "queuedMessages").mockResolvedValue({
        items: [
          waiting("1", "Also update the README."),
          ...(after === "gone"
            ? []
            : [waiting("2", "And the changelog.", { state: after })]),
          waiting("3", "Then run the tests."),
        ],
      });
      fireEvent.click(
        screen.getByRole("button", { name: "Remove: And the changelog." }),
      );
      if (said === null) {
        await waitFor(() => expect(texts()).toHaveLength(2));
        expect(screen.queryByRole("status")).toBeNull();
      } else expect(await screen.findByRole("status")).toHaveTextContent(said);
      // Sent, it is the gateway's as sent, out of the block; a failure leaves it waiting.
      await waitFor(() =>
        expect(texts().includes("And the changelog.")).toBe(after === "held"),
      );
    },
  );

  it("takes the block away with the last one, and gives the box the focus", () => {
    const props = {
      ...defaults,
      held: holding({ held: [waiting("1", "Also update the README.")] }),
    };
    const { rerender } = render(<Composer {...props} />);
    const remove = screen.getByRole("button", {
      name: "Remove: Also update the README.",
    });
    remove.focus();
    fireEvent.click(remove);
    rerender(<Composer {...props} held={holding()} />);
    expect(
      screen.queryByRole("region", { name: "Waiting to send" }),
    ).toBeNull();
    expect(box()).toHaveFocus();
  });
});

describe("WEB-U-647 a click on a waiting message edits it; it keeps waiting until the edit is sent", () => {
  it("puts its text and files in an empty box, the caret at the end, and asks nothing of the gateway", () => {
    const onCancel = vi.fn();
    const onReplace = vi.fn(() => Promise.resolve("removed" as const));
    const attachments = files();
    render(
      <Composer
        {...defaults}
        attachments={attachments}
        held={holding({
          held: [
            waiting("1", "Also update the README.", {
              attachments: ["uploads/notes.txt"],
            }),
          ],
          onCancel,
          onReplace,
        })}
      />,
    );
    const edit = screen.getByRole("button", {
      name: "Edit: Also update the README.",
    });
    // A button: Enter and Space press it as a click does.
    expect(edit.tagName).toBe("BUTTON");
    expect(edit).toHaveAttribute("type", "button");
    fireEvent.click(edit);
    expect(box()).toHaveValue("Also update the README.");
    expect(box()).toHaveFocus();
    expect(box().selectionStart).toBe("Also update the README.".length);
    expect(box().selectionEnd).toBe("Also update the README.".length);
    expect(attachments.adopt).toHaveBeenCalledExactlyOnceWith([
      "uploads/notes.txt",
    ]);
    // Still waiting, marked as being edited; the gateway knows nothing of it.
    const [item] = within(list()).getAllByRole("listitem");
    expect(item).toHaveTextContent("Being edited");
    expect(onCancel).not.toHaveBeenCalled();
    expect(onReplace).not.toHaveBeenCalled();
  });

  it("puts it after a blank line when the box has a draft", () => {
    render(
      <Composer
        {...defaults}
        held={holding({ held: [waiting("1", "Also update the README.")] })}
      />,
    );
    fireEvent.change(box(), { target: { value: "Thanks." } });
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the README." }),
    );
    expect(box()).toHaveValue("Thanks.\n\nAlso update the README.");
    expect(box().selectionStart).toBe(box().value.length);
  });

  it("sends the edit by removing the waiting message first, then sending the edit", async () => {
    const calls: string[] = [];
    const onReplace = vi.fn((id: string) => {
      calls.push(`remove ${id}`);
      return Promise.resolve("removed" as const);
    });
    const onSend = vi.fn((text: string) => {
      calls.push(`send ${text}`);
      return Promise.resolve(true);
    });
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
    await waitFor(() =>
      expect(calls).toEqual(["remove 1", "send Also update the README."]),
    );
    expect(box()).toHaveValue("");
  });

  it("edits one message at a time", () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [
            waiting("1", "Also update the README."),
            waiting("2", "And the changelog."),
          ],
        })}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the README." }),
    );
    expect(
      screen.queryByRole("button", { name: "Edit: And the changelog." }),
    ).toBeNull();
    // It still waits and can still be removed.
    expect(
      screen.getByRole("button", { name: "Remove: And the changelog." }),
    ).toBeVisible();
  });

  it("sends the waiting message as written on Stop and send now, and says the edit is still in the box", async () => {
    const onSend = vi.fn(() => Promise.resolve(true));
    const onReplace = vi.fn(() => Promise.resolve("removed" as const));
    const onSendNow = vi.fn(() => Promise.resolve("run-1"));
    render(
      <Composer
        {...defaults}
        onSend={onSend}
        held={holding({
          held: [waiting("1", "Also update the READNE.")],
          onReplace,
          onSendNow,
        })}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Edit: Also update the READNE." }),
    );
    fireEvent.change(box(), { target: { value: "Also update the README." } });
    fireEvent.click(screen.getByRole("button", { name: "Stop and send now" }));
    expect(onSendNow).toHaveBeenCalledOnce();
    expect(onReplace).not.toHaveBeenCalled();
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Stopped the agent and sent your waiting messages as one. What it had done is kept. Your edit is still in the box.",
    );
    expect(box()).toHaveValue("Also update the README.");
  });

  it("offers no edit of another person's message, only the owner's ✕", () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("2", "Add the licence.", { author: other })],
          canCancel: () => true,
        })}
      />,
    );
    expect(screen.queryByRole("button", { name: /^Edit/ })).toBeNull();
    expect(
      screen.getByRole("button", { name: "Remove: Add the licence." }),
    ).toBeVisible();
  });

  it("offers no edit where the page can't replace a message", () => {
    render(
      <Composer
        {...defaults}
        held={holding({
          held: [waiting("1", "Also update the README.")],
          onReplace: null,
        })}
      />,
    );
    expect(screen.queryByRole("button", { name: /^Edit/ })).toBeNull();
  });
});
