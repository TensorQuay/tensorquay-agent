import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";

import { api, ApiError } from "../api/client";
import type { Attachments } from "../files/use-attachments";
import { useT } from "../i18n/I18nProvider";
import type { QueuedMessage } from "../protocol/generated/api";

import { Composer, type HeldMessages } from "./Composer";
import type { Transcript } from "./types";
import { useHeldMessages } from "./use-held";

// The waiting block (design note waiting-messages, the Product Owner's approved mock-up of 18 Dec 2026): the messages a
// person sent while the agent works stand in one "Waiting to send" block over the message box, said once, as the one
// message the agent gets; one Stop and send now; ✕ removes one; a click puts one in the box to edit, and it keeps
// waiting until the edit is sent.

const running: Transcript["run"] = { id: "run-1", status: "running" };
const idle: Transcript["run"] = { id: null, status: "idle" };
const me = { id: "u-me", email: "me@example.invalid" };
const other = { id: "u-other", email: "colleague@example.invalid" };
const defaults = {
  run: running,
  sandbox: "ready" as const,
  sending: false,
  cancelling: false,
  onSend: vi.fn(() => Promise.resolve(true)),
  onStop: vi.fn(() => Promise.resolve()),
};

/** As the composer's other tests have it: no run going unless a test says so. */
const idleDefaults = { ...defaults, run: idle };

const waiting = (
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

const holding = (overrides: Partial<HeldMessages> = {}): HeldMessages => ({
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
function files(): Attachments & { adopt: Mock<Attachments["adopt"]> } {
  return {
    items: [],
    limit: 25 * 1024 * 1024,
    refused: 0,
    add: vi.fn(),
    remove: vi.fn(),
    clear: vi.fn(),
    adopt: vi.fn<Attachments["adopt"]>(),
    uploadHeld: vi.fn(),
    paths: [],
    uploading: false,
    failed: false,
  };
}

const block = () => screen.getByRole("region", { name: "Waiting to send" });
const list = () =>
  screen.getByRole("list", { name: "Messages waiting for the agent" });
const box = () =>
  screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });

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
    const held = useHeldMessages("c-1", 0, true);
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
