import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { useState, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useFirstMessage } from "../conversations/use-first-message";
import type { Conversation } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { me } from "../test/workspaces";
import { emptyTranscript } from "../transcript/reducer";
import { unanswered } from "../transcript/unanswered";
import { useActions } from "../transcript/use-actions";
import { toastStore } from "../ui/toast-store";

import { unsent, UNSENT_KEY } from "./boxes";
// Loaded first: the clock here is a fake one, and a part loads in real time.
import "../transcript/left-behind";
import "./restore";
import { forgetUnsent, returned } from "./store";
import { useUnsent } from "./use-unsent";

const push = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ push }) }));

const ANA = "0195d8c0-0000-7000-8000-000000000001";
const BEN = "0195d8c0-0000-7000-8000-000000000002";
const TEXT = "Order 12 oak chairs.\nDeliver before Friday.";
const TASK = `task:${conversationId}`;
const ready = { ...emptyTranscript(), sandbox: "ready" as const };
const conversation: Conversation = {
  id: conversationId,
  owner_id: ANA,
  title: "Order 12 oak chairs.",
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "message",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  last_activity_at: "2026-01-01T00:00:00Z",
  workspace_id: conversationId,
  mcp_servers: [],
  connectors: [],
  team: null,
};

function Box({
  name = TASK,
  account = ANA,
  sending = null as string | null,
  making = null as string | null,
}) {
  const [text, setText] = useState("");
  const lost = useUnsent({
    name,
    account,
    text,
    setText,
    sending,
    files: false,
    making,
  });
  return (
    <>
      {lost}
      <textarea
        aria-label="Message"
        value={text}
        onChange={(event) => setText(event.target.value)}
      />
    </>
  );
}
const box = () => screen.getByRole<HTMLTextAreaElement>("textbox");
const write = (value: string) => fireEvent.change(box(), { target: { value } });
const stored = () => sessionStorage.getItem(UNSENT_KEY) ?? "";
const toasts = () => toastStore.snapshot().map((toast) => toast.message);
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

type Answer = number | "lost" | "taken" | "unstarted";
/** What the gateway says to each request in turn; the last one goes on. "taken" is an acceptance, "unstarted" one whose sandbox failed. */
let answers: Answer[];
let asked: { path: string; key: string | null }[];
/** Who is signed in on this browser: another tab may change it. "out" is nobody, "away" a gateway that can't say. */
let who: string;

beforeEach(() => {
  vi.useFakeTimers();
  push.mockClear();
  asked = [];
  who = ANA;
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input, init) => {
      const path = typeof input === "string" ? input : "";
      if (path === "/api/v1/auth/me")
        return who === "out" || who === "away"
          ? Response.json(
              {
                error: { code: "unauthorized", message: "", retryable: false },
              },
              { status: who === "out" ? 401 : 502 },
            )
          : Response.json({ ...me, id: who });
      asked.push({
        path,
        key: new Headers(init?.headers).get("idempotency-key"),
      });
      const answer = answers[Math.min(asked.length, answers.length) - 1];
      await new Promise((done) => setTimeout(done, 100));
      if (answer === "lost") throw new TypeError("Failed to fetch");
      if (typeof answer === "number")
        return Response.json(
          { error: { code: "busy", message: "No.", retryable: false } },
          { status: answer },
        );
      return path.endsWith("/messages")
        ? Response.json(
            {
              accepted: true,
              conversation_id: conversationId,
              message_id: "7",
              held: false,
            },
            {
              status: 202,
              headers:
                answer === "unstarted"
                  ? { "x-tqa-execution-status": "failed" }
                  : {},
            },
          )
        : Response.json(conversation, { status: 201 });
    }),
  );
});
afterEach(async () => {
  // A box keeps its text as it goes, a moment later.
  cleanup();
  await vi.advanceTimersByTimeAsync(10);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  for (const toast of toastStore.snapshot()) toastStore.dismiss(toast.id);
  unanswered.clear();
  returned.clear();
  unsent.returned = false;
  sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});

/** Sends from a task's page and leaves before the answer. */
async function sendAndLeave(text = TEXT, files: string[] = []) {
  const page = render(<Box sending={text} />);
  const actions = renderHook(() => useActions(conversationId, ready));
  act(() => void actions.result.current.send(text, files));
  await pass(10);
  actions.unmount();
  page.unmount();
}

describe("WEB-U-626 a message refused after its person left is back in its box", () => {
  it("is in the box when they come back, and said where they are", async () => {
    answers = [409];
    await sendAndLeave();
    await pass(500);
    expect(asked).toHaveLength(1);
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0]).toContain("back in its box");
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(TEXT);
  });

  it("goes into the box that its person has open again", async () => {
    answers = [409];
    await sendAndLeave();
    render(<Box />);
    await pass(500);
    expect(box()).toHaveValue(TEXT);
  });

  it("comes before what they have written meanwhile, and leaves the caret where they type", async () => {
    answers = [409];
    await sendAndLeave();
    render(<Box />);
    write("And two tables");
    box().focus();
    box().setSelectionRange(3, 3);
    await pass(500);
    expect(box()).toHaveValue(`${TEXT}\n\nAnd two tables`);
    expect(box().selectionStart).toBe(TEXT.length + 2 + 3);
    expect(box().selectionEnd).toBe(TEXT.length + 2 + 3);
  });

  it("waits until an input method has finished its word", async () => {
    answers = [409];
    await sendAndLeave();
    render(<Box />);
    box().focus();
    fireEvent.compositionStart(box());
    write("に");
    await pass(1000);
    expect(box()).toHaveValue("に");
    write("日本");
    fireEvent.compositionEnd(box());
    await pass(100);
    expect(box()).toHaveValue(`${TEXT}\n\n日本`);
  });

  it("doesn't wait for an input method whose box is gone", async () => {
    answers = [409];
    await sendAndLeave();
    const old = render(<Box />);
    box().focus();
    fireEvent.compositionStart(box());
    old.unmount();
    render(<Box />);
    await pass(500);
    expect(box()).toHaveValue(TEXT);
  });

  it("waits until another message from that box has gone", async () => {
    answers = [409];
    await sendAndLeave();
    const page = render(<Box sending="The next one" />);
    await pass(500);
    expect(box()).toHaveValue("");
    page.rerender(<Box />);
    await pass(100);
    expect(box()).toHaveValue(TEXT);
  });

  it("comes before a text that they wrote and left there too", async () => {
    answers = [409];
    await sendAndLeave();
    const page = render(<Box />);
    write("And two tables");
    page.unmount();
    await pass(500);
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(`${TEXT}\n\nAnd two tables`);
  });

  it("asks for its files again", async () => {
    answers = [409];
    await sendAndLeave(TEXT, ["uploads/a.csv"]);
    await pass(500);
    const page = render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(TEXT);
    expect(page.container).toHaveTextContent(/attach/i);
  });

  it("asks for its files again in a box that is open", async () => {
    answers = [409];
    await sendAndLeave(TEXT, ["uploads/a.csv"]);
    const page = render(<Box />);
    await pass(500);
    expect(box()).toHaveValue(TEXT);
    expect(page.container).toHaveTextContent(/attach/i);
  });

  it("doesn't take another person's kept text along", async () => {
    answers = [409];
    await sendAndLeave();
    sessionStorage.setItem(
      UNSENT_KEY,
      JSON.stringify({
        [TASK]: {
          account: BEN,
          text: "Ben's own",
          files: false,
          mode: "",
          at: Date.now(),
        },
      }),
    );
    await pass(500);
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(TEXT);
  });

  it("is there also where the browser stores nothing", async () => {
    answers = [409];
    const refused = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(() => {
        throw new DOMException("No room", "QuotaExceededError");
      });
    try {
      await sendAndLeave();
      unsent.returned = false;
      await pass(500);
      render(<Box />);
      await pass(50);
      expect(box()).toHaveValue(TEXT);
    } finally {
      refused.mockRestore();
    }
  });

  it("isn't another person's", async () => {
    answers = [409];
    await sendAndLeave();
    await pass(500);
    render(<Box account={BEN} />);
    await pass(50);
    expect(box()).toHaveValue("");
    expect(stored()).toBe("");
  });

  it.each([
    ["Sign out", () => forgetUnsent(), "/c/1", 409],
    ["the task's deletion", () => undefined, "/c/1", 404],
  ])("is gone after %s", async (_, end, path, status) => {
    answers = [status];
    await sendAndLeave();
    end();
    window.history.replaceState(null, "", path);
    await pass(500);
    expect(toasts()).toEqual([]);
    expect(stored()).toBe("");
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue("");
  });
});

describe("WEB-U-626 a session that ended by itself", () => {
  it("keeps the text for its person, and says nothing at sign-in", async () => {
    answers = [401];
    await sendAndLeave();
    window.history.replaceState(null, "", "/login");
    await pass(500);
    expect(toasts()).toEqual([]);
    expect(stored()).toContain("12 oak chairs");
  });
});

describe("WEB-U-626 without a clear answer the same message is asked for again", () => {
  it.each([
    ["a lost line", "lost" as const, 2],
    ["a server's error", 502, 1],
  ])("%s, then accepted: nowhere but in the task", async (_, first, calls) => {
    answers = [...Array<Answer>(calls).fill(first), "taken"];
    await sendAndLeave();
    await pass(3000);
    expect(asked).toHaveLength(calls + 1);
    expect(new Set(asked.map((one) => one.key)).size).toBe(1);
    expect(toasts()).toEqual([]);
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue("");
    expect(stored()).toBe("");
  });

  it("gives up after the second time, and the same text is still the same message", async () => {
    answers = [502];
    await sendAndLeave();
    await pass(1900);
    expect(asked).toHaveLength(1);
    await pass(12_000);
    expect(asked).toHaveLength(3);
    expect(toasts()).toHaveLength(1);
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(TEXT);
    answers = ["taken"];
    const actions = renderHook(() => useActions(conversationId, ready));
    act(() => void actions.result.current.send(TEXT));
    await pass(500);
    expect(asked.at(-1)?.key).toBe(asked[0]?.key);
  });

  it("gives up: says that it may not have arrived, not that it wasn't sent", async () => {
    answers = [502];
    await sendAndLeave();
    await pass(20_000);
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0]).toContain("“Send” may not have reached the task");
  });

  it("a clear refusal isn't asked again", async () => {
    answers = [409];
    await sendAndLeave();
    await pass(20_000);
    expect(asked).toHaveLength(1);
  });

  it("a sandbox that didn't start is a clear answer", async () => {
    answers = ["unstarted"];
    await sendAndLeave();
    await pass(20_000);
    expect(asked).toHaveLength(1);
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(TEXT);
  });

  it("a sandbox that didn't start: the notice says so, and nothing of a box (WEB-U-637)", async () => {
    answers = ["unstarted"];
    await sendAndLeave();
    await pass(500);
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0]).toMatch(
      /^Not sent\. .*environment couldn't be started/,
    );
    expect(toasts()[0]).not.toContain("box");
  });

  it("Sign out ends it", async () => {
    answers = [502];
    await sendAndLeave();
    await pass(500);
    forgetUnsent();
    await pass(20_000);
    expect(asked).toHaveLength(1);
    expect(toasts()).toEqual([]);
    expect(stored()).toBe("");
  });
});

describe("WEB-U-626 New task, refused after its person left", () => {
  async function start(attach?: () => Promise<string[] | null>) {
    const page = renderHook(() => useFirstMessage("local", "workstation"), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={new QueryClient()}>
          {children}
        </QueryClientProvider>
      ),
    });
    const open = render(<Box name="new" sending={TEXT} />);
    act(() => void page.result.current.send(TEXT, attach));
    await pass(10);
    page.unmount();
    open.unmount();
    await pass(1000);
  }
  const texts = async () => {
    const found: string[] = [];
    for (const name of ["new", TASK]) {
      const page = render(<Box name={name} />);
      await pass(50);
      found.push(box().value);
      page.unmount();
      await pass(50);
    }
    return found;
  };

  it("while its task was made: back in New task's box", async () => {
    answers = [409];
    await start();
    expect(toasts()).toHaveLength(1);
    expect(await texts()).toEqual([TEXT, ""]);
  });

  it("while its message went out: in the new task's box", async () => {
    answers = ["taken", 409];
    await start();
    expect(toasts()).toHaveLength(1);
    expect(await texts()).toEqual(["", TEXT]);
  });

  it("its environment didn't start: said as on the new task's card (WEB-U-637)", async () => {
    answers = ["taken", "unstarted"];
    await start();
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0]).toMatch(
      /^Not sent\. .*environment couldn't be started/,
    );
    expect(toasts()[0]).not.toContain("box");
  });

  it("when a file failed: in the new task's box", async () => {
    answers = ["taken"];
    await start(() => Promise.resolve(null));
    expect(asked).toHaveLength(1);
    expect(await texts()).toEqual(["", TEXT]);
  });

  it("its workspace is gone: back in New task's box", async () => {
    answers = [404];
    await start();
    expect(toasts()).toHaveLength(1);
    expect(await texts()).toEqual([TEXT, ""]);
  });

  // Another tab signed out and in: what is asked for now would be that person's.
  it.each([
    ["New task's", () => start()],
    ["a task's", () => sendAndLeave()],
  ])(
    "%s isn't sent as someone else who has signed in meanwhile",
    async (_, left) => {
      answers = [502, "taken"];
      await left();
      expect(asked).toHaveLength(1);
      who = BEN;
      await pass(20_000);
      expect(asked).toHaveLength(1);
      expect(toasts()).toEqual([]);
      const page = render(<Box name="new" account={BEN} />);
      await pass(50);
      expect(box()).toHaveValue("");
      page.unmount();
      await pass(50);
      expect(stored()).toBe("");
    },
  );

  it("waits for the gateway to say who is signed in", async () => {
    answers = [502, "taken"];
    await start();
    who = "away";
    await pass(1500);
    expect(asked).toHaveLength(1);
    who = ANA;
    await pass(10_000);
    expect(asked.length).toBeGreaterThan(1);
    expect(toasts()).toEqual([]);
  });

  it("its task is made once, however often the message is asked for", async () => {
    answers = ["taken", 502, "taken"];
    await start();
    await pass(3000);
    expect(asked.map((one) => one.path.split("/").pop())).toEqual([
      "conversations",
      "messages",
      "messages",
    ]);
    expect(await texts()).toEqual(["", ""]);
  });

  it.each([
    [502, true],
    [409, false],
  ])(
    "after %s, the text sent from the task's box is the same message: %s",
    async (status, same) => {
      answers = ["taken", status];
      await start();
      await pass(20_000);
      const first = asked[1]?.key;
      const count = asked.length;
      answers = ["taken"];
      const actions = renderHook(() => useActions(conversationId, ready));
      act(() => void actions.result.current.send(TEXT));
      await pass(500);
      expect(asked).toHaveLength(count + 1);
      expect(asked.at(-1)?.key === first).toBe(same);
    },
  );

  it("without a clear answer it goes on from where it was", async () => {
    answers = [502, "taken"];
    await start();
    await pass(3000);
    expect(asked.map((one) => one.path.split("/").pop())).toEqual([
      "conversations",
      "conversations",
      "messages",
    ]);
    expect(asked[1]?.key).toBe(asked[0]?.key);
    expect(toasts()).toEqual([]);
    expect(await texts()).toEqual(["", ""]);
    expect(push).not.toHaveBeenCalled();
  });
});

describe("WEB-U-626 New task, loaded again before its message is on its way", () => {
  const leave = () => fireEvent(window, new Event("pagehide"));
  it.each(["new", TASK])("keeps the text for the box of %s", async (making) => {
    render(<Box name="new" sending={TEXT} making={making} />);
    await pass(10);
    leave();
    expect(Object.keys(JSON.parse(stored()) as object)).toEqual([making]);
    expect(stored()).toContain("12 oak chairs");
  });

  it("keeps nothing once the message is on its way", async () => {
    render(<Box name="new" sending={TEXT} />);
    await pass(10);
    leave();
    expect(stored()).toBe("");
  });

  it("keeps nothing for a reader who only looked away, or who went to another page", async () => {
    const page = render(<Box name="new" sending={TEXT} making="new" />);
    await pass(10);
    const look = (state: string) => {
      vi.spyOn(document, "visibilityState", "get").mockReturnValue(
        state as DocumentVisibilityState,
      );
      fireEvent(document, new Event("visibilitychange"));
    };
    look("hidden");
    expect(stored()).toContain("12 oak chairs");
    look("visible");
    expect(stored()).toBe("");
    page.unmount();
    await pass(10);
    expect(stored()).toBe("");
  });
});

// Found on 19 Dec 2026: a phone that showed another app while a new task's photo went up had kept the first message for
// the task, and the task's box held it again once it had gone.
describe("WEB-U-623 New task's first message, kept in the background, has gone", () => {
  let files: (paths: string[]) => void;
  const attach = () =>
    new Promise<string[]>((done) => {
      files = done;
    });
  /** As New task does it: the box is empty from Enter on, and a message that was refused is back in it. */
  function NewTask() {
    const action = useFirstMessage("local", "workstation");
    const [text, setText] = useState("");
    const lost = useUnsent({
      name: "new",
      account: ANA,
      text,
      setText,
      sending: action.pending ? (action.text ?? "") : null,
      making: action.making,
      files: false,
    });
    const start = async () => {
      setText("");
      if (!(await action.send(TEXT, attach))) setText(TEXT);
    };
    return (
      <>
        {lost}
        <textarea
          aria-label="New task"
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        <button type="button" onClick={() => void start()}>
          Start
        </button>
      </>
    );
  }
  const look = (state: string) => {
    vi.spyOn(document, "visibilityState", "get").mockReturnValue(
      state as DocumentVisibilityState,
    );
    fireEvent(document, new Event("visibilitychange"));
  };
  const kept = () =>
    Object.entries(
      JSON.parse(stored() || "{}") as Record<string, { text: string }>,
    ).map(([name, one]) => [name, one.text]);
  const inTask = () => screen.getByRole("textbox", { name: "Message" });
  /** Start is pressed, and the tab goes to the background while the task is made, or while the files go up. */
  async function start(hidden: "making" | "uploading" = "uploading") {
    const page = render(
      <QueryClientProvider client={new QueryClient()}>
        <NewTask />
      </QueryClientProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    if (hidden === "making") {
      await pass(50);
      look("hidden");
      expect(kept()).toEqual([["new", TEXT]]);
      await pass(100);
    } else {
      await pass(150);
      look("hidden");
    }
    expect(kept()).toEqual([[TASK, TEXT]]);
    return page;
  }

  it.each(["making", "uploading"] as const)(
    "keeps it while the files go up, and nothing once it is on its way (hidden while %s)",
    async (hidden) => {
      answers = ["taken"];
      const page = await start(hidden);
      await pass(1000);
      expect(kept()).toEqual([[TASK, TEXT]]);
      files([]);
      // The gateway may have it already, and a phone may end the tab before the answer.
      await pass(50);
      expect(kept()).toEqual([]);
      await pass(200);
      expect(push).toHaveBeenCalledOnce();
      page.unmount();
      look("visible");
      render(<Box />);
      await pass(10);
      expect(inTask()).toHaveValue("");
    },
  );

  it("is never in the task's box when that opens before the answer", async () => {
    answers = ["taken"];
    const page = await start();
    files([]);
    await pass(50);
    look("visible");
    page.unmount();
    render(<Box />);
    await pass(10);
    expect(inTask()).toHaveValue("");
    await pass(250);
    expect(inTask()).toHaveValue("");
  });

  it("keeps it once, in New task's box, when the gateway refused it", async () => {
    answers = ["taken", 409];
    await start();
    files([]);
    await pass(250);
    expect(push).not.toHaveBeenCalled();
    expect(kept()).toEqual([["new", TEXT]]);
    look("visible");
    expect(screen.getByRole("textbox", { name: "New task" })).toHaveValue(TEXT);
    expect(kept()).toEqual([]);
    render(<Box />);
    await pass(10);
    expect(inTask()).toHaveValue("");
  });

  it.each(["And two tables.", TEXT])(
    "leaves what the person has written in the new task meanwhile: %j",
    async (words) => {
      answers = ["taken"];
      const page = await start();
      look("visible");
      page.unmount();
      const task = render(<Box />);
      write(words);
      task.unmount();
      files([]);
      await pass(250);
      expect(kept()).toEqual([[TASK, words]]);
      render(<Box />);
      await pass(10);
      expect(inTask()).toHaveValue(words);
    },
  );
});

describe("WEB-U-623 a message refused while nobody looks", () => {
  it("is kept as it is back in its box", async () => {
    const look = vi.spyOn(document, "visibilityState", "get");
    look.mockReturnValue("visible");
    const page = render(<Box />);
    write(TEXT);
    page.rerender(<Box sending={TEXT} />);
    write("");
    look.mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    await pass(10);
    expect(stored()).toBe("");
    page.rerender(<Box />);
    write(TEXT);
    await pass(10);
    expect(stored()).toContain("12 oak chairs");
  });
});

describe("WEB-U-626 the same words later are another message", () => {
  const say = async (text: string) => {
    const actions = renderHook(() => useActions(conversationId, ready));
    const count = asked.length;
    act(() => void actions.result.current.send(text));
    await pass(500);
    actions.unmount();
    expect(asked).toHaveLength(count + 1);
    return asked.at(-1)?.key;
  };

  it("after another message was accepted, on the page", async () => {
    answers = [502, "taken"];
    const first = await say("Yes");
    await say("No");
    expect(await say("Yes")).not.toBe(first);
  });

  it("after another message was accepted, once it was given back", async () => {
    answers = [502];
    await sendAndLeave("Yes");
    await pass(20_000);
    const first = asked[0]?.key;
    answers = ["taken"];
    await say("Yes, the second one");
    expect(await say("Yes")).not.toBe(first);
  });

  it("New task's first words too", async () => {
    answers = ["taken", 502];
    const page = renderHook(() => useFirstMessage("local", "workstation"), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={new QueryClient()}>
          {children}
        </QueryClientProvider>
      ),
    });
    act(() => void page.result.current.send("Yes"));
    await pass(10);
    page.unmount();
    await pass(20_000);
    const first = asked[1]?.key;
    answers = ["taken"];
    await say("No");
    expect(await say("Yes")).not.toBe(first);
  });

  it("but not one that is being asked for again", async () => {
    answers = [502, "taken"];
    await sendAndLeave("Yes");
    await pass(500);
    await say("No");
    await pass(3000);
    expect(asked).toHaveLength(3);
    expect(asked[2]?.key).toBe(asked[0]?.key);
    expect(toasts()).toEqual([]);
  });

  it("nor one without a clear answer that was sent after the accepted one", async () => {
    const answer: ((status: number) => void)[] = [];
    const keys: (string | null)[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn<typeof globalThis.fetch>((_, init) => {
        keys.push(new Headers(init?.headers).get("idempotency-key"));
        return new Promise((done) =>
          answer.push((status) =>
            done(
              Response.json(
                status === 202
                  ? {
                      accepted: true,
                      conversation_id: conversationId,
                      message_id: "7",
                      held: false,
                    }
                  : {
                      error: { code: "busy", message: "No.", retryable: false },
                    },
                { status },
              ),
            ),
          ),
        );
      }),
    );
    const slow = renderHook(() => useActions(conversationId, ready));
    act(() => void slow.result.current.send("No"));
    await pass(10);
    const actions = renderHook(() => useActions(conversationId, ready));
    act(() => void actions.result.current.send("Yes"));
    await pass(10);
    answer[1]?.(502);
    await pass(10);
    answer[0]?.(202);
    await pass(10);
    act(() => void actions.result.current.send("Yes"));
    await pass(10);
    expect(keys[2]).toBe(keys[1]);
    answer[2]?.(202);
    await pass(10);
  });

  it.each([
    ["the first time", false],
    ["again after the agent failed", true],
  ])(
    "pressed twice at once, %s: one message, and its key stays",
    async (_, failed) => {
      answers = ["taken"];
      const actions = renderHook(
        (now: Parameters<typeof useActions>[1]) =>
          useActions(conversationId, now),
        { initialProps: ready },
      );
      if (failed) {
        act(() => void actions.result.current.send("Yes"));
        await pass(500);
        actions.rerender({
          ...ready,
          actionFailure: { code: "model_unreachable", generation: 1 },
        });
      }
      const before = asked.length;
      answers = [502];
      act(() => {
        void actions.result.current.send("Yes");
        void actions.result.current.send("Yes");
      });
      await pass(500);
      expect(asked).toHaveLength(before + 1);
      if (failed) expect(asked[1]?.key).not.toBe(asked[0]?.key);
      actions.unmount();
      expect(await say("Yes")).toBe(asked[before]?.key);
    },
  );

  it("pressed twice at once and left: the text is back in its box", async () => {
    answers = [409];
    const page = render(<Box sending={TEXT} />);
    const actions = renderHook(() => useActions(conversationId, ready));
    act(() => {
      void actions.result.current.send(TEXT);
      void actions.result.current.send(TEXT);
    });
    await pass(10);
    actions.unmount();
    page.unmount();
    await pass(500);
    expect(toasts()).toHaveLength(1);
    render(<Box />);
    await pass(50);
    expect(box()).toHaveValue(TEXT);
  });

  it("a press that never went out leaves nothing behind", async () => {
    answers = ["taken"];
    const actions = renderHook(() => useActions(conversationId, ready));
    act(() => {
      void actions.result.current.send("Yes");
      void actions.result.current.send("No");
    });
    await pass(500);
    expect(asked).toHaveLength(1);
    expect(unanswered.size).toBe(0);
  });

  it("after the older words were accepted at the second try", async () => {
    answers = [502, 502, "taken"];
    const yes = await say("Yes");
    const no = await say("No");
    expect(await say("Yes")).toBe(yes);
    expect(await say("No")).not.toBe(no);
  });

  it("and the late answer of an old copy doesn't end a new one's key", async () => {
    answers = ["taken"];
    const actions = renderHook(() => useActions(conversationId, ready));
    act(() => void actions.result.current.send("Yes"));
    await pass(50);
    const copy = renderHook(() => useActions(conversationId, ready));
    act(() => void copy.result.current.send("Yes"));
    await pass(60);
    // The first has its answer, the copy not yet.
    expect(asked[1]?.key).toBe(asked[0]?.key);
    answers = [502];
    const third = renderHook(() => useActions(conversationId, ready));
    act(() => void third.result.current.send("Yes"));
    await pass(500);
    expect(asked[2]?.key).not.toBe(asked[0]?.key);
    expect(await say("Yes")).toBe(asked[2]?.key);
  });

  it("leaves another task's alone", async () => {
    answers = [502, "taken"];
    const first = await say("Yes");
    const other = renderHook(() =>
      useActions("0195d8c0-0000-7000-8000-00000000000f", ready),
    );
    act(() => void other.result.current.send("No"));
    await pass(500);
    other.unmount();
    expect(await say("Yes")).toBe(first);
  });
});
