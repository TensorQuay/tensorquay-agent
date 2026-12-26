import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { choose } from "../test/picker";
import { NARROW } from "../ui/use-narrow";

import { ChannelComposer } from "./ChannelComposer";
import type { ChannelPost, ChannelUpload } from "./contract";

type Post = (write: ChannelPost, files: readonly string[]) => Promise<void>;

function show(
  props: Partial<Parameters<typeof ChannelComposer>[0]> = {},
  post = vi.fn<Post>(() => Promise.resolve()),
) {
  render(
    <ChannelComposer
      memberRole="member"
      state="open"
      replyTo={null}
      onCancelReply={vi.fn()}
      onPost={post}
      {...props}
    />,
  );
  return post;
}

const form = () => screen.getByRole("form", { name: "Post to the channel" });
/** Chooses Message, Propose or To-do (the composer's modes, WEB-U-524). */
const mode = (label: "Message" | "Propose" | "To-do") =>
  fireEvent.click(within(form()).getByRole("button", { name: label }));
/** Types into the field labelled `label`, or, for a standard picker (WEB-U-134), chooses the choice so worded. */
const type = (label: string, value: string) => {
  const box = within(form()).queryByLabelText(label);
  if (box) fireEvent.change(box, { target: { value } });
  else choose(label, value, form());
};
const send = () =>
  fireEvent.click(within(form()).getByRole("button", { name: "Send" }));

// ADR-0014; WEB-U-063, as 18.2's composer has it (WEB-U-524, the mock of 17 Nov 2026): one box, Message, Propose or
// To-do, the first line of a proposal or to-do its title.
describe("WEB-U-063 the channel composer", () => {
  it("posts a message, and nothing when it is empty", async () => {
    const post = show();
    send();
    expect(post).not.toHaveBeenCalled();
    type("Your message", "Hello.");
    send();
    await vi.waitFor(() =>
      expect(post).toHaveBeenCalledWith(
        { body: { type: "text", text: "Hello." } },
        [],
      ),
    );
  });

  it("is one box whose mode makes a proposal or a to-do of it, its first line the title", () => {
    show();
    expect(
      within(form()).getByRole("button", { name: "Message" }),
    ).toHaveAttribute("aria-pressed", "true");
    mode("Propose");
    expect(
      within(form()).getByLabelText("Proposal: its first line is the title"),
    ).toBeVisible();
    mode("To-do");
    expect(
      within(form()).getByLabelText("To-do: its first line is the title"),
    ).toBeVisible();
    mode("Message");
    expect(within(form()).getByLabelText("Your message")).toBeVisible();
  });

  it("posts a proposal with its voting window", async () => {
    const post = show();
    mode("Propose");
    type(
      "Proposal: its first line is the title",
      "Ship Friday\nThe build is green.",
    );
    type("Votes close after", "30 minutes");
    send();
    await vi.waitFor(() =>
      expect(post).toHaveBeenCalledWith(
        {
          body: {
            type: "proposal",
            title: "Ship Friday",
            text: "The build is green.",
            window_seconds: 1800,
          },
        },
        [],
      ),
    );
  });

  it("posts a to-do with how many may take it on, its title as its spec when it has one line", async () => {
    const post = show();
    mode("To-do");
    type("To-do: its first line is the title", "Write the changelog");
    type("Who may take it on", "A number of members");
    type("How many", "3");
    send();
    await vi.waitFor(() =>
      expect(post).toHaveBeenCalledWith(
        {
          body: {
            type: "task",
            title: "Write the changelog",
            spec: "Write the changelog",
            claims: 3,
          },
        },
        [],
      ),
    );
  });

  it("keeps a too long first line, saying the title's bound", async () => {
    const post = show();
    mode("Propose");
    type("Proposal: its first line is the title", "x".repeat(201));
    send();
    expect(
      await within(form()).findByText(
        "The first line is the title: keep it to 200 characters.",
      ),
    ).toBeVisible();
    expect(post).not.toHaveBeenCalled();
  });

  it("replies to a post, and can stop replying", async () => {
    const onCancelReply = vi.fn();
    const post = show({ replyTo: 7, onCancelReply });
    expect(within(form()).getByText("Replying to #7")).toBeVisible();
    type("Your message", "Looks right.");
    send();
    await vi.waitFor(() =>
      expect(post).toHaveBeenCalledWith(
        { parent: 7, body: { type: "text", text: "Looks right." } },
        [],
      ),
    );
    fireEvent.click(
      within(form()).getByRole("button", { name: "Stop replying" }),
    );
    expect(onCancelReply).toHaveBeenCalled();
  });

  it("says why when the post is refused, keeping the text", async () => {
    const post = show(
      {},
      vi.fn(() => Promise.reject(new ApiError(409, "channel_ended", "x"))),
    );
    type("Your message", "Late note");
    send();
    expect(
      await within(form()).findByText(
        "This channel has ended; nothing more can be posted.",
      ),
    ).toBeVisible();
    expect(within(form()).getByLabelText("Your message")).toHaveValue(
      "Late note",
    );
    expect(post).toHaveBeenCalledTimes(1);
  });

  it("reads only for an observer", () => {
    show({ memberRole: "observer" });
    expect(screen.queryByRole("form")).toBeNull();
    expect(
      screen.getByText("You can only read this channel, not post."),
    ).toBeVisible();
  });

  it("reads only on an ended channel", () => {
    show({ state: "ended" });
    expect(screen.queryByRole("form")).toBeNull();
    expect(
      screen.getByText("This channel has ended; it can be read, not added to."),
    ).toBeVisible();
  });

  it("reads only for an administrator who isn't a member", () => {
    show({ memberRole: null });
    expect(screen.queryByRole("form")).toBeNull();
    expect(
      screen.getByText("You can read this channel; only its members post."),
    ).toBeVisible();
  });
});

const file = (name: string, size = 2048) =>
  new File([new Uint8Array(size)], name);
const choose_files = (...files: File[]) =>
  fireEvent.change(
    within(form()).getByLabelText("Choose files to attach", {
      selector: "input",
    }),
    {
      target: { files },
    },
  );

// WEB-U-524 (18.2 slice 3; ADR-0014's amendment of 20 Nov 2026, A9): files are attached as they are chosen, each a chip
// with its size that can be removed (the upload goes too), and sent with the post; a refusal says why in plain words.
describe("WEB-U-524 files on a post", () => {
  it("attaches, removes and sends files with the post", async () => {
    let n = 0;
    const upload = vi.fn((chosen: File) =>
      Promise.resolve<ChannelUpload>({
        id: `u-${++n}`,
        name: chosen.name,
        size: chosen.size,
      }),
    );
    const remove = vi.fn(() => Promise.resolve());
    const post = show({ onUpload: upload, onRemoveUpload: remove });
    choose_files(file("q3.pdf"), file("notes.txt", 3));
    const chips = await within(form()).findByRole("list", {
      name: "Files to send",
    });
    await vi.waitFor(() =>
      expect(within(chips).getAllByRole("listitem")).toHaveLength(2),
    );
    expect(chips).toHaveTextContent("q3.pdf · 2 kB");
    fireEvent.click(
      within(chips).getByRole("button", { name: "Remove notes.txt" }),
    );
    expect(remove).toHaveBeenCalledWith("u-2");
    type("Your message", "The price list.");
    send();
    await vi.waitFor(() =>
      expect(post).toHaveBeenCalledWith(
        { body: { type: "text", text: "The price list." } },
        ["u-1"],
      ),
    );
    await vi.waitFor(() =>
      expect(
        within(form()).queryByRole("list", { name: "Files to send" }),
      ).toBeNull(),
    );
  });

  it("says why a file wasn't attached", async () => {
    const upload = vi.fn((chosen: File) =>
      Promise.reject(
        chosen.name === "huge.zip"
          ? new ApiError(413, "upload_too_large", "x")
          : new ApiError(409, "uploads_full", "x"),
      ),
    );
    show({ onUpload: upload });
    choose_files(file("huge.zip"));
    expect(
      await within(form()).findByText(
        "huge.zip is larger than a file may be here.",
      ),
    ).toBeVisible();
    choose_files(file("more.pdf"));
    expect(
      await within(form()).findByText(
        "This channel has no room for more.pdf: its files are full. Remove a file you haven't sent, or ask its owner to make room.",
      ),
    ).toBeVisible();
  });
});

// TEST: WEB-U-787
// Decided on 25 Dec 2026: Enter sends a message, as in a task. A proposal's or to-do's first line is its title, so there
// Enter goes on to the next line. A post can't be edited or taken back, so the box says what Enter does.
describe("WEB-U-787 Enter in a channel's message box", () => {
  const box = () => screen.getByRole<HTMLTextAreaElement>("textbox");
  /** Presses Enter in the box; whether the browser would still make its new line. */
  const enter = (keys: Parameters<typeof fireEvent.keyDown>[1] = {}) =>
    fireEvent.keyDown(box(), { key: "Enter", ...keys });
  const write = (value: string) =>
    fireEvent.change(box(), { target: { value } });
  const said = (text: string) => [{ body: { type: "text", text } }, []];
  /** The screen: a finger or a mouse, in a phone's width or a wider one. */
  const screenHas = (finger: boolean, narrow: boolean) =>
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === NARROW ? narrow : finger,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    }));
  afterEach(() => vi.unstubAllGlobals());

  it("sends a message once, also when the key is held, and never an empty one", async () => {
    const post = show();
    expect(enter()).toBe(false);
    write("Hello.");
    expect(enter({ repeat: true })).toBe(false);
    expect(post).not.toHaveBeenCalled();
    expect(enter()).toBe(false);
    await vi.waitFor(() => expect(box()).toHaveValue(""));
    expect(post.mock.calls).toEqual([said("Hello.")]);
  });

  it("makes a new line with Shift, and leaves an input method's Enter alone", () => {
    const post = show();
    write("Hello.");
    expect(enter({ shiftKey: true })).toBe(true);
    expect(enter({ isComposing: true })).toBe(true);
    expect(post).not.toHaveBeenCalled();
  });

  it("sends a thread's reply, and with Ctrl or Cmd a message too", async () => {
    const reply = vi.fn<Post>(() => Promise.resolve());
    const { unmount } = render(
      <ChannelComposer
        memberRole="member"
        state="open"
        replyTo={4}
        onCancelReply={vi.fn()}
        onPost={reply}
        thread
      />,
    );
    write("Yes.");
    enter();
    await vi.waitFor(() => expect(box()).toHaveValue(""));
    expect(reply.mock.calls).toEqual([
      [{ parent: 4, body: { type: "text", text: "Yes." } }, []],
    ]);
    unmount();
    const post = show();
    for (const key of [{ ctrlKey: true }, { metaKey: true }]) {
      write("Hello.");
      enter(key);
      await vi.waitFor(() => expect(box()).toHaveValue(""));
    }
    expect(post).toHaveBeenCalledTimes(2);
  });

  it.each(["Propose", "To-do"] as const)(
    "goes on to the details in %s, and Ctrl+Enter sends",
    async (label) => {
      const post = show();
      mode(label);
      write("Ship on Friday");
      expect(enter()).toBe(true);
      expect(post).not.toHaveBeenCalled();
      expect(enter({ ctrlKey: true })).toBe(false);
      await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
      expect(post.mock.calls[0]?.[0].body).toMatchObject({
        title: "Ship on Friday",
      });
    },
  );

  it("says why nothing goes during an upload, and sends after it", async () => {
    let done: (upload: ChannelUpload) => void = () => undefined;
    const post = show({
      onUpload: () =>
        new Promise<ChannelUpload>((resolve) => {
          done = resolve;
        }),
    });
    fireEvent.change(
      document.querySelector<HTMLInputElement>('input[type="file"]')!,
      { target: { files: [new File(["a"], "plan.txt")] } },
    );
    write("See the plan.");
    enter();
    const why = "A file is still uploading. Send again once it is done.";
    expect(await screen.findByRole("alert")).toHaveTextContent(why);
    expect(post).not.toHaveBeenCalled();
    done({ id: "upload-1", name: "plan.txt", size: 1 });
    await vi.waitFor(() => expect(screen.queryByText(why)).toBeNull());
    enter();
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post.mock.calls[0]?.[1]).toEqual(["upload-1"]);
  });

  it("says it until the last of the uploads has ended, and never for a later one", async () => {
    const running: ((upload: ChannelUpload) => void)[] = [];
    show({
      onUpload: () =>
        new Promise<ChannelUpload>((resolve) => running.push(resolve)),
    });
    const pick = async (name: string) => {
      const before = running.length;
      fireEvent.change(
        document.querySelector<HTMLInputElement>('input[type="file"]')!,
        { target: { files: [new File(["a"], name)] } },
      );
      await vi.waitFor(() => expect(running).toHaveLength(before + 1));
    };
    const end = async (index: number, name: string) => {
      running[index]?.({ id: name, name, size: 1 });
      await screen.findByRole("button", { name: `Remove ${name}` });
    };
    await pick("a.txt");
    write("See the plan.");
    enter();
    expect(await screen.findByRole("alert")).toBeVisible();
    await pick("b.txt");
    expect(screen.getByRole("alert")).toBeVisible();
    await end(0, "a.txt");
    expect(screen.getByRole("alert")).toBeVisible();
    await end(1, "b.txt");
    expect(screen.queryByRole("alert")).toBeNull();
    // Nobody pressed Enter in this one.
    await pick("c.txt");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says in the empty box what Enter does", () => {
    screenHas(false, false);
    show();
    const hint = "Enter to send · Shift+Enter for a new line";
    const line = "Enter for a new line · Ctrl+Enter to send";
    expect(box().placeholder).toBe(`Your message\n${hint}`);
    expect(box().rows).toBe(2);
    mode("Propose");
    expect(box().placeholder).toContain(line);
    mode("To-do");
    expect(box().placeholder).toContain(line);
  });

  // A thread is narrow on a wide screen too, and the channel's own box beside it says the keys (decided on 26 Dec 2026).
  it("keeps a thread's empty box one line, without the keys", () => {
    screenHas(false, false);
    show({ thread: true, replyTo: 4 });
    expect(box().placeholder).toBe("Reply in the thread");
    expect(box().rows).toBe(1);
  });

  // At a phone's width the hint took a third line in an empty box (decided on 26 Dec 2026).
  it.each([
    ["a finger", true, false],
    ["a finger in a phone's width", true, true],
    ["a mouse in a phone's width", false, true],
  ])(
    "keeps the empty box one line, without the keys, for %s",
    (_, by, narrow) => {
      screenHas(by, narrow);
      show();
      expect(box().placeholder).toBe("Your message");
      expect(box().rows).toBe(1);
      mode("Propose");
      expect(box().placeholder).toBe("Proposal: its first line is the title");
      expect(box().rows).toBe(1);
    },
  );
});
