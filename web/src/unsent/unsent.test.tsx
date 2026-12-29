import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  StartProvider,
  useConversationStart,
} from "../conversations/StartProvider";

import { unsent, UNSENT_KEY, type OpenBox } from "./boxes";
import { restoreUnsent } from "./restore";
import {
  forgetBox,
  forgetUnsent,
  keepUnsent,
  returned,
  returnText,
  sweepUnsent,
  UNSENT_LIFE_MS,
  UNSENT_MAX,
} from "./store";
import { useUnsent } from "./use-unsent";

const ANA = "0195d8c0-0000-7000-8000-000000000001";
const BEN = "0195d8c0-0000-7000-8000-000000000002";
const TEXT = "Order 12 oak chairs.\nDeliver before Friday.";

function Box({
  name = "task:1",
  account = ANA,
  sending = null,
  files = false,
}: {
  name?: string;
  account?: string | undefined;
  sending?: string | null;
  files?: boolean;
}) {
  const [text, setText] = useState("");
  const [mode, setMode] = useState("text");
  const lost = useUnsent({
    name,
    account,
    text,
    setText,
    sending,
    files,
    mode,
    setMode,
  });
  return (
    <>
      {lost}
      <output>{mode}</output>
      <textarea
        aria-label="Message"
        value={text}
        onChange={(event) => setText(event.target.value)}
      />
    </>
  );
}
const box = () => screen.getByRole<HTMLTextAreaElement>("textbox");
const write = (text: string) =>
  fireEvent.change(box(), { target: { value: text } });
const stored = () => sessionStorage.getItem(UNSENT_KEY);
const keep = (more: object = {}) =>
  sessionStorage.setItem(
    UNSENT_KEY,
    JSON.stringify({
      "task:1": {
        account: ANA,
        text: TEXT,
        files: false,
        mode: "text",
        at: Date.now(),
        ...more,
      },
    }),
  );
/** Long enough for the lazy part to load and for a text to come back, were it to. */
const settled = async () => {
  await import("./restore");
  await new Promise((resolve) => setTimeout(resolve, 20));
};

beforeEach(() => {
  sessionStorage.clear();
  returned.clear();
  unsent.returned = false;
  // A page that an earlier test sent to sign-in is here again.
  fireEvent(document, new Event("visibilitychange"));
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// WEB-U-607: what is kept of a message box when the session ends, for whom and how long.
describe("WEB-U-607 unsent text", () => {
  it("stores nothing while the person types", () => {
    render(<Box />);
    write(TEXT);
    expect(stored()).toBeNull();
  });

  it("is back once the session ended, and out of the storage only once the box holds it", async () => {
    const page = render(<Box />);
    write(TEXT);
    keepUnsent("me");
    page.unmount();
    expect(stored()).toContain("oak chairs");
    render(<Box />);
    expect(stored()).toContain("oak chairs");
    await waitFor(() => expect(box().value).toBe(TEXT));
    expect(stored()).toBeNull();
  });

  it("is still there when the box is mounted twice, in strict mode and again later", async () => {
    keep();
    const first = render(
      <StrictMode>
        <Box />
      </StrictMode>,
    );
    await waitFor(() => expect(box().value).toBe(TEXT));
    first.unmount();
    render(<Box />);
    await waitFor(() => expect(box().value).toBe(TEXT));
  });

  it("stays stored when the box goes before its text is in it", async () => {
    keep();
    render(<Box />).unmount();
    await settled();
    expect(stored()).toContain("oak chairs");
  });

  it("stays stored until the box says that it holds it", () => {
    keep();
    const late: OpenBox = {
      name: "task:1",
      account: ANA,
      text: "",
      setText: vi.fn(),
      sending: null,
      files: false,
      showLost: () => undefined,
    };
    unsent.boxes.add(late);
    restoreUnsent(late);
    expect(late.setText).toHaveBeenCalledExactlyOnceWith(TEXT);
    // Asked for, not yet shown: were the box to go now, the next one would still find the text.
    late.changed?.();
    expect(stored()).toContain("oak chairs");
    late.text = TEXT;
    late.changed?.();
    expect(stored()).toBeNull();
    unsent.boxes.delete(late);
  });

  it("doesn't come back after it was sent", async () => {
    keep();
    const page = render(<Box />);
    await waitFor(() => expect(box().value).toBe(TEXT));
    write("");
    page.unmount();
    render(<Box />);
    await settled();
    expect(box().value).toBe("");
    expect(stored()).toBeNull();
  });

  it("leaves what the person has already begun", async () => {
    keep();
    render(<Box />);
    write("Cancel the chairs");
    await settled();
    expect(box().value).toBe("Cancel the chairs");
    expect(stored()).toBeNull();
  });

  it("goes when another person signs in", async () => {
    keep();
    render(<Box account={BEN} />);
    await settled();
    expect(box().value).toBe("");
    expect(stored()).toBeNull();
    keep();
    sweepUnsent(BEN);
    expect(stored()).toBeNull();
  });

  it("stays stored for a page that isn't opened", async () => {
    keep();
    render(<Box name="task:2" />);
    await settled();
    expect(box().value).toBe("");
    expect(stored()).toContain("oak chairs");
  });

  it("is forgotten by Sign out, also when the session ends after signing out failed", () => {
    keep();
    render(<Box />);
    write(TEXT);
    forgetUnsent();
    expect(stored()).toBeNull();
    keepUnsent("me");
    expect(stored()).toBeNull();
    write(`${TEXT} And a table.`);
    keepUnsent("me");
    expect(stored()).toContain("And a table.");
  });

  it("goes after 12 hours, by its own timer", () => {
    vi.useFakeTimers();
    keep();
    sweepUnsent();
    vi.advanceTimersByTime(UNSENT_LIFE_MS - 1);
    expect(stored()).toContain("oak chairs");
    vi.advanceTimersByTime(1);
    expect(stored()).toBeNull();
  });

  it("goes when a sleeping computer's tab is shown after 12 hours", () => {
    keep({ at: Date.now() - UNSENT_LIFE_MS });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(stored()).toBeNull();
  });

  it("keeps a message whose own request was refused, and not one that may have arrived", () => {
    render(<Box sending={TEXT} />);
    keepUnsent("me");
    expect(stored()).toBeNull();
    keepUnsent("message");
    expect(stored()).toContain("oak chairs");
  });

  // Far over what one message takes: a paste is kept until its person shortened it (WEB-U-850). Nobody types a million.
  it("keeps a text up to a million characters and nothing of a longer one", () => {
    expect(UNSENT_MAX).toBe(1_000_000);
    render(<Box />);
    write("a".repeat(UNSENT_MAX + 1));
    keepUnsent("me");
    expect(stored()).toBeNull();
    write("a".repeat(UNSENT_MAX));
    keepUnsent("me");
    expect(stored()?.length).toBeGreaterThan(UNSENT_MAX);
  });

  it("asks for the files again until some are attached", async () => {
    keep({ files: true, mode: "proposal" });
    const page = render(<Box />);
    expect(
      await screen.findByText("Your files weren't kept. Attach them again."),
    ).toBeVisible();
    expect(screen.getByText("proposal")).toBeVisible();
    page.rerender(<Box files />);
    expect(screen.queryByText(/weren't kept/)).toBeNull();
  });

  it("reads past a storage it can't read, and works without one", () => {
    sessionStorage.setItem(UNSENT_KEY, "{not json");
    expect(sweepUnsent().size).toBe(0);
    expect(stored()).toBeNull();
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("refused");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("refused");
    });
    render(<Box />);
    write(TEXT);
    expect(() => keepUnsent("me")).not.toThrow();
    expect(box().value).toBe(TEXT);
  });
});

/** The tab goes to the background, or comes to the front again. */
const show = (state: "hidden" | "visible") => {
  vi.spyOn(document, "visibilityState", "get").mockReturnValue(state);
  fireEvent(document, new Event("visibilitychange"));
};
const reload = () => fireEvent(window, new Event("pagehide"));
const textOf = (name = "task:1") =>
  (JSON.parse(stored() ?? "{}") as Record<string, { text: string }>)[name]
    ?.text;

// WEB-U-623: what is written stays in its box while this tab is open, until it is sent.
describe("WEB-U-623 a text stays until it is sent", () => {
  // The guide: "Text you haven't sent stays in its message box while this browser tab is open". A long paste can't be sent
  // as it is, and its person shortens it or makes a file of it (WEB-U-850, found by reading on 27 Dec 2026: it was gone
  // after a reload, without a word).
  it("WEB-U-850 keeps a text that is too long to send, whole", async () => {
    const paste = "Order 12 oak chairs.\n".repeat(10_000);
    expect(paste.length).toBeGreaterThan(3 * 64 * 1024);
    const page = render(<Box />);
    write(paste);
    await settled();
    reload();
    expect(textOf()).toBe(paste);
    page.unmount();
    await settled();
    render(<Box />);
    await waitFor(() => expect(box().value === paste).toBe(true));
  });

  it("WEB-U-850 a storage that is full gives up the longest text, never the one just written", async () => {
    // A browser's limit for a tab, here a small one: it refuses the whole value and keeps the last.
    const set = Reflect.get(Storage.prototype, "setItem");
    const full = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(function (this: Storage, key, value) {
        if (value.length > 300_000) throw new DOMException("", "QuotaExceeded");
        set.call(this, key, value);
      });
    for (const [name, text] of [
      ["task:1", "a".repeat(200_000)],
      ["task:2", "b".repeat(150_000)],
      ["task:3", TEXT],
    ] as const) {
      const page = render(<Box name={name} />);
      write(text);
      await settled();
      page.unmount();
      await settled();
    }
    full.mockRestore();
    expect(textOf("task:3")).toBe(TEXT);
    expect(textOf("task:2")).toHaveLength(150_000);
    expect(textOf("task:1")).toBeUndefined();
  });

  it("WEB-U-850 a storage that takes nothing any more keeps what it has", async () => {
    const first = render(<Box />);
    write(TEXT);
    await settled();
    first.unmount();
    await settled();
    const full = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(() => {
        throw new DOMException("", "QuotaExceeded");
      });
    const second = render(<Box name="task:2" />);
    write("Another text.");
    await settled();
    second.unmount();
    await settled();
    full.mockRestore();
    expect(textOf("task:1")).toBe(TEXT);
  });

  it("is back after another page and in its own box only", async () => {
    const page = render(<Box />);
    write(TEXT);
    page.unmount();
    await settled();
    const other = render(<Box name="task:2" />);
    await settled();
    expect(box()).toHaveValue("");
    other.unmount();
    render(<Box />);
    await waitFor(() => expect(box()).toHaveValue(TEXT));
  });

  it("moves with the task when the same box goes to another", async () => {
    const page = render(<Box />);
    write(TEXT);
    page.rerender(<Box name="task:2" />);
    await settled();
    expect(textOf()).toBe(TEXT);
    expect(textOf("task:2")).toBeUndefined();
  });

  it("is back when the box closes and opens at once", async () => {
    const page = render(<Box />);
    write(TEXT);
    page.unmount();
    render(<Box />);
    await settled();
    await waitFor(() => expect(box()).toHaveValue(TEXT));
  });

  it("comes back to the task that a box leaves and enters at once", async () => {
    const page = render(<Box />);
    write(TEXT);
    page.rerender(<Box name="task:2" />);
    write("");
    page.rerender(<Box />);
    await settled();
    await waitFor(() => expect(box()).toHaveValue(TEXT));
  });

  it("is given up with New task pressed on its own page, and is back from any other", async () => {
    function Pages({ at }: { at: "new" | "task:1" }) {
      const { version, start } = useConversationStart();
      return (
        <>
          <button onClick={() => start()}>New task</button>
          <Box key={at === "new" ? version : at} name={at} />
        </>
      );
    }
    const pages = (at: "new" | "task:1") => (
      <StartProvider>
        <Pages at={at} />
      </StartProvider>
    );
    const press = () => fireEvent.click(screen.getByRole("button"));
    const page = render(pages("new"));
    write("Plan the launch.");
    page.rerender(pages("task:1"));
    write(TEXT);
    // From a task: its text waits there, and New task's is back.
    press();
    page.rerender(pages("new"));
    await waitFor(() => expect(box().value).toBe("Plan the launch."));
    press();
    await settled();
    expect(box().value).toBe("");
    expect(stored() ?? "").not.toContain("launch");
    page.rerender(pages("task:1"));
    await waitFor(() => expect(box().value).toBe(TEXT));
    press();
    page.rerender(pages("new"));
    await settled();
    expect(box().value).toBe("");
    // What is written after it is kept again.
    write("Plan the party.");
    page.rerender(pages("task:1"));
    page.rerender(pages("new"));
    await waitFor(() => expect(box().value).toBe("Plan the party."));
  });

  it("is kept as the page goes, with the box's mode and files", async () => {
    render(<Box files />);
    write(TEXT);
    await settled();
    reload();
    expect(JSON.parse(stored() ?? "{}")).toMatchObject({
      "task:1": { account: ANA, text: TEXT, files: true, mode: "text" },
    });
  });

  it("is kept while the tab is in the background, where a phone may end it, and not after", async () => {
    render(<Box />);
    write(TEXT);
    await settled();
    show("hidden");
    expect(textOf()).toBe(TEXT);
    show("visible");
    expect(stored()).toBeNull();
    expect(box()).toHaveValue(TEXT);
  });

  it("goes when it was sent or emptied, also one that came back", async () => {
    keep();
    const page = render(<Box />);
    await waitFor(() => expect(box()).toHaveValue(TEXT));
    write("");
    reload();
    expect(stored()).toBeNull();
    write("Another.");
    show("hidden");
    expect(textOf()).toBe("Another.");
    write("");
    page.unmount();
    await settled();
    expect(stored()).toBeNull();
    render(<Box />);
    await settled();
    expect(box()).toHaveValue("");
  });

  it("isn't kept while it is being sent, but what was written behind it is", async () => {
    const page = render(<Box />);
    write(TEXT);
    await settled();
    page.rerender(<Box sending={TEXT} files />);
    reload();
    expect(stored()).toBeNull();
    write("And 4 tables.");
    reload();
    expect(textOf()).toBe("And 4 tables.");
  });

  it("stays stored when the page goes before it is back in its box", async () => {
    keep();
    const page = render(<Box />);
    page.unmount();
    reload();
    await settled();
    expect(textOf()).toBe(TEXT);
    render(<Box />);
    reload();
    expect(textOf()).toBe(TEXT);
  });

  // A task started in this window holds its first message as on its way until its history is here (19 Dec 2026).
  it("waits for a message on its way, and is back once that has gone", async () => {
    keep();
    const page = render(<Box sending="Keep our orders." />);
    await settled();
    expect(box()).toHaveValue("");
    expect(textOf()).toBe(TEXT);
    page.rerender(<Box />);
    await waitFor(() => expect(box()).toHaveValue(TEXT));
    expect(stored()).toBeNull();
    page.unmount();
    await settled();
    expect(textOf()).toBe(TEXT);
  });

  it("stays stored when the page goes again while it waits for that message", async () => {
    keep();
    const page = render(<Box sending="Keep our orders." />);
    await settled();
    reload();
    page.unmount();
    await settled();
    expect(textOf()).toBe(TEXT);
  });

  it("gives way to what the person began while it waited for that message", async () => {
    keep();
    const page = render(<Box sending="Keep our orders." />);
    await settled();
    write("Another.");
    page.rerender(<Box />);
    await settled();
    expect(box()).toHaveValue("Another.");
    expect(stored()).toBeNull();
  });

  it("stays stored for a task whose box was just another's, emptied", async () => {
    const page = render(<Box name="task:2" />);
    write("Never mind.");
    write("");
    await settled();
    keep();
    page.rerender(<Box />);
    reload();
    expect(textOf()).toBe(TEXT);
  });

  it("stays as it was kept for sign-in, however the page then goes", async () => {
    render(<Box sending={TEXT} />);
    await settled();
    keepUnsent("message");
    write(" ");
    reload();
    expect(textOf()).toBe(TEXT);
    // Back from sign-in to the page as it was: it goes on as before.
    show("visible");
    write("New.");
    reload();
    expect(textOf()).toBe("New.");
  });

  it("is in the page's memory when the storage refuses", async () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("full");
    });
    const page = render(<Box />);
    write(TEXT);
    page.unmount();
    await settled();
    render(<Box />);
    await waitFor(() => expect(box()).toHaveValue(TEXT));
  });

  it("isn't kept after Sign out, for nobody, or for a deleted task", async () => {
    const page = render(<Box />);
    write(TEXT);
    await settled();
    forgetUnsent();
    reload();
    expect(stored()).toBeNull();
    write("Gone with its task.");
    forgetBox("task:1");
    page.unmount();
    await settled();
    expect(stored()).toBeNull();
    render(<Box account="" name="task:3" />);
    write(TEXT);
    reload();
    expect(stored()).toBeNull();
  });
});

describe("WEB-U-623 a box that waits for a message on its way", () => {
  const FIRST = "Price the pine shelves.";
  it("stays stored for its own task only when the box goes to another while it waits", async () => {
    keep();
    const page = render(<Box sending={FIRST} />);
    await settled();
    page.rerender(<Box name="task:2" />);
    await settled();
    expect(box()).toHaveValue("");
    expect(textOf()).toBe(TEXT);
    expect(textOf("task:2")).toBeUndefined();
    page.rerender(<Box />);
    await waitFor(() => expect(box()).toHaveValue(TEXT));
  });

  it("keeps the person's text, and drops the stored one once, when they write and leave while it waits", async () => {
    keep();
    const page = render(<Box sending={FIRST} />);
    await settled();
    write("Another.");
    page.unmount();
    await settled();
    expect(textOf()).toBe("Another.");
    render(<Box />);
    await waitFor(() => expect(box()).toHaveValue("Another."));
  });

  it("never brings the old text back once it has gone out again at once", async () => {
    keep();
    const page = render(<Box sending={FIRST} />);
    await settled();
    page.rerender(<Box />);
    await waitFor(() => expect(box()).toHaveValue(TEXT));
    write("");
    page.rerender(<Box sending={TEXT} />);
    page.rerender(<Box />);
    await settled();
    expect(box()).toHaveValue("");
    expect(stored()).toBeNull();
    page.unmount();
    render(<Box />);
    await settled();
    expect(box()).toHaveValue("");
  });

  it("gives two waiting boxes their own texts", async () => {
    sessionStorage.setItem(
      UNSENT_KEY,
      JSON.stringify({
        new: {
          account: ANA,
          text: "For New task.",
          files: false,
          mode: "text",
          at: Date.now(),
        },
        "task:1": {
          account: ANA,
          text: TEXT,
          files: false,
          mode: "text",
          at: Date.now(),
        },
      }),
    );
    const Two = ({ a, b }: { a: string | null; b: string | null }) => (
      <>
        <Box name="new" sending={a} />
        <Box sending={b} />
      </>
    );
    const page = render(<Two a="One." b={FIRST} />);
    await settled();
    page.rerender(<Two a={null} b={FIRST} />);
    await waitFor(() =>
      expect(screen.getAllByRole("textbox")[0]).toHaveValue("For New task."),
    );
    expect(screen.getAllByRole("textbox")[1]).toHaveValue("");
    page.rerender(<Two a={null} b={null} />);
    await waitFor(() =>
      expect(screen.getAllByRole("textbox")[1]).toHaveValue(TEXT),
    );
    expect(screen.getAllByRole("textbox")[0]).toHaveValue("For New task.");
  });

  it("puts a refused message before the waiting text once, each of them once", async () => {
    keep();
    const page = render(<Box sending={FIRST} />);
    await settled();
    returnText("task:1", FIRST, false);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(box()).toHaveValue("");
    page.rerender(<Box />);
    await waitFor(() => expect(box()).toHaveValue(`${FIRST}\n\n${TEXT}`));
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(box()).toHaveValue(`${FIRST}\n\n${TEXT}`);
    expect(stored()).toBeNull();
    page.unmount();
    await settled();
    expect(textOf()).toBe(`${FIRST}\n\n${TEXT}`);
  });
});
