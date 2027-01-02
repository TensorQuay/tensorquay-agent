import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import { live } from "../api/reach";
import { LIMITS } from "../test/user";
import { ErrorMessage } from "../ui/ErrorMessage";
import { Toast } from "../ui/Toast";
import { toastStore } from "../ui/toast-store";

import { Unreachable } from "./Unreachable";

const me = {
  id: "0195d8c0-0000-7000-8000-000000000001",
  email: "admin@example.invalid",
  role: "admin",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};
const TASK = "0195d8c0-0000-7000-8000-0000000000a1";
const SAID =
  "The server hasn’t answered for a while. If this goes on, reload the page: your browser then shows what is wrong.";

/** What the server does: an HTTP status, or no answer at all, as with a certificate the browser no longer accepts. */
let answer: number | "nothing" | "silence";
const fetched = vi.fn((_: RequestInfo | URL, init?: RequestInit) => {
  if (init?.signal?.aborted)
    return Promise.reject(new DOMException("aborted", "AbortError"));
  if (answer === "nothing")
    return Promise.reject(new TypeError("Failed to fetch"));
  // Cables pulled behind a switch: the request stays open until the page gives up on it.
  if (answer === "silence")
    return new Promise<Response>((_resolve, reject) => {
      init?.signal?.addEventListener("abort", () =>
        reject(new DOMException("aborted", "AbortError")),
      );
    });
  return Promise.resolve(
    Response.json(
      answer === 200 ? me : { error: { code: "internal", message: "x" } },
      { status: answer },
    ),
  );
});
const reload = vi.fn();

const seconds = (count: number) =>
  act(() => vi.advanceTimersByTimeAsync(count * 1000));
/** A page's own request, as a list or a task's page sends it; its failure is that page's to show. */
const asks = (signal?: AbortSignal) =>
  act(() =>
    api.conversation(TASK, signal).then(
      () => undefined,
      () => undefined,
    ),
  );
const notices = () => screen.queryAllByRole("alert");

function open() {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Unreachable />
      <Toast />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", fetched);
  const { href, origin, pathname, search } = window.location;
  vi.stubGlobal("location", { href, origin, pathname, search, reload });
  answer = 200;
});
afterEach(async () => {
  // The next test begins with a server that answers.
  answer = 200;
  await asks();
  cleanup();
  for (const { id } of toastStore.snapshot()) toastStore.dismiss(id);
  // What its queries still had to say is said on this test's clock.
  await vi.advanceTimersByTimeAsync(1000);
  fetched.mockClear();
  reload.mockClear();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

// WEB-U-629: the Product Owner's screen of 16 Dec 2026: "The server could not be reached", and Try again did nothing,
// however often. A browser that stops trusting a replaced certificate fails every request of an open page and shows why
// only when the page itself is loaded.
describe("WEB-U-629 a server that no longer answers", () => {
  it("is said once, with a reload, after a while without any answer", async () => {
    open();
    answer = "nothing";
    await asks();
    await seconds(6);
    expect(notices()).toHaveLength(0);
    await seconds(6);
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toHaveTextContent(SAID);
    await asks();
    await seconds(30);
    expect(notices()).toHaveLength(1);
    act(() => screen.getByRole("button", { name: "Reload the page" }).click());
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("is not said for a cut that is over, nor while the server answers with an error", async () => {
    open();
    answer = "nothing";
    await asks();
    await seconds(5);
    answer = 500;
    await seconds(60);
    expect(notices()).toHaveLength(0);
    // A cut later on starts the time again.
    answer = "nothing";
    await asks();
    await seconds(5);
    expect(notices()).toHaveLength(0);
  });

  it.each([200, 401, 500])(
    "is taken back at the first answer (%i), whoever asked",
    async (status) => {
      open();
      answer = "nothing";
      await asks();
      await seconds(12);
      expect(notices()).toHaveLength(1);
      answer = status;
      await asks();
      expect(notices()).toHaveLength(0);
    },
  );

  it("stays away once dismissed, until the server has answered in between", async () => {
    open();
    answer = "nothing";
    await asks();
    await seconds(12);
    act(() => screen.getByRole("button", { name: /^Dismiss/ }).click());
    await seconds(30);
    expect(notices()).toHaveLength(0);
    answer = 200;
    await seconds(5);
    answer = "nothing";
    await asks();
    await seconds(12);
    expect(notices()).toHaveLength(1);
  });

  it("isn't said while the browser itself is offline, nor for a request the page took back", async () => {
    open();
    answer = "nothing";
    const left = new AbortController();
    left.abort();
    await asks(left.signal);
    await seconds(30);
    expect(fetched).toHaveBeenCalledTimes(1);

    await asks();
    act(() => void window.dispatchEvent(new Event("offline")));
    await seconds(30);
    expect(notices()).toHaveLength(0);
    act(() => void window.dispatchEvent(new Event("online")));
    await seconds(12);
    expect(notices()).toHaveLength(1);
  });

  it("goes while the browser is offline and comes back with it", async () => {
    open();
    answer = "nothing";
    await asks();
    await seconds(12);
    expect(notices()).toHaveLength(1);
    act(() => void window.dispatchEvent(new Event("offline")));
    expect(notices()).toHaveLength(0);
    act(() => void window.dispatchEvent(new Event("online")));
    expect(notices()).toHaveLength(1);
  });

  it("is said when requests are left without a word until they time out", async () => {
    open();
    answer = "silence";
    const asked = api.conversation(TASK).catch(() => undefined);
    await seconds(11);
    expect(notices()).toHaveLength(0);
    await seconds(11);
    await asked;
    expect(notices()).toHaveLength(1);
  });

  it("asks nothing while the server answers", async () => {
    open();
    await asks();
    await seconds(120);
    expect(fetched).toHaveBeenCalledTimes(1);
  });
});

// WEB-U-728 (the Product Owner's screen of 23 Dec 2026): a page left open overnight went on showing a watcher's output,
// while Stop watchers and the sidebar failed. Its live stream is open, so the server runs: the browser refuses the
// page's new requests, as after a renewed certificate, and only a page load helps.
describe("WEB-U-728 a page the browser cut off while its stream goes on", () => {
  const CUT_OFF =
    "The server is running, but this page can’t reach it any more. Its certificate may have been renewed: reload the page.";
  /** A live stream as the page holds one; `readyState` 1 is open, 0 connecting again, 2 closed. */
  let stream: EventTarget & { readyState: number };
  let signs: ReturnType<typeof setInterval>;
  beforeEach(() => {
    stream = Object.assign(new EventTarget(), { readyState: 1 });
    live(stream);
    // The server's sign of life, which comes on an open stream however quiet its task is.
    signs = setInterval(() => {
      if (stream.readyState === 1) stream.dispatchEvent(new Event("alive"));
    }, 1_000);
  });
  afterEach(() => {
    clearInterval(signs);
    stream.readyState = 2;
  });

  it("says so within seconds, in words of its own, and offers the reload", async () => {
    open();
    answer = "nothing";
    await asks();
    await seconds(2);
    expect(notices()).toHaveLength(0);
    await seconds(2);
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toHaveTextContent(CUT_OFF);
    screen.getByRole("button", { name: "Reload the page" }).click();
    expect(reload).toHaveBeenCalledOnce();
    // It stands as long as it is true, once, and goes with the first answer.
    await seconds(30);
    expect(notices()).toHaveLength(1);
    answer = 200;
    await seconds(3);
    expect(notices()).toHaveLength(0);
  });

  it("says nothing when one request is cut and the next is answered", async () => {
    open();
    answer = "nothing";
    await asks();
    answer = 200;
    await seconds(30);
    expect(notices()).toHaveLength(0);
  });

  it("keeps to the plain notice and its 8 seconds once the stream isn't open", async () => {
    stream.readyState = 0;
    open();
    answer = "nothing";
    await asks();
    await seconds(5);
    expect(notices()).toHaveLength(0);
    await seconds(5);
    expect(notices()[0]).toHaveTextContent(SAID);
  });

  // Found by a review on 1 Jan 2027: a server that lost its power closes no stream, and the page said that it was running.
  it("never says so of a stream that is only open", async () => {
    clearInterval(signs);
    open();
    answer = "nothing";
    await asks();
    await seconds(5);
    expect(notices()).toHaveLength(0);
    await seconds(5);
    expect(notices()[0]).toHaveTextContent(SAID);
    expect(notices()[0]).not.toHaveTextContent(/is running/);
  });

  it("turns to the plain notice when the stream ends too", async () => {
    open();
    answer = "nothing";
    await asks();
    await seconds(4);
    expect(notices()[0]).toHaveTextContent(CUT_OFF);
    stream.readyState = 0;
    await seconds(6);
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toHaveTextContent(SAID);
  });
});

// The Product Owner's screen of 1 Jan 2027: a run went on in the page, while the band and the sidebar said that the server
// couldn't be reached. Requests that get no answer in time beside an open stream aren't a server that is away.
describe("WEB-U-962 requests that find no answer in time while the stream goes on", () => {
  const WINDOWS =
    "No answer for a while, but your agents go on working. If many windows of TensorQuay Agent are open in this browser, close some: it allows only a few connections at once.";
  const SLOW =
    "The server is slow to answer. Your agents go on working, and this page goes on by itself.";
  const AWAY =
    "The server hasn’t answered for a while. If many windows of TensorQuay Agent are open in this browser, close some. Otherwise reload the page: your browser then shows what is wrong.";
  let stream: EventTarget & { readyState: number };
  beforeEach(() => {
    stream = Object.assign(new EventTarget(), { readyState: 1 });
    live(stream);
  });
  /** The run goes on: its stream brings something every few seconds. */
  const hears = async (count: number) => {
    for (let passed = 0; passed < count; passed += 5) {
      stream.dispatchEvent(new MessageEvent("message", { data: "{}" }));
      await seconds(5);
    }
  };
  afterEach(() => {
    stream.readyState = 2;
  });
  // Not in act(): it would stay open as long as the request does, and hold the next test's.
  const wait = () => void api.conversation(TASK).catch(() => undefined);
  const over = (protocol: string) => {
    const { href, origin, pathname, search } = window.location;
    vi.stubGlobal("location", {
      href,
      origin,
      pathname,
      search,
      reload,
      protocol,
    });
  };

  it.each([
    ["http:", WINDOWS],
    ["https:", SLOW],
  ])(
    "says what helps over %s, and offers no reload",
    async (protocol, said) => {
      over(protocol);
      open();
      answer = "silence";
      wait();
      await hears(70);
      expect(notices()).toHaveLength(1);
      expect(notices()[0]).toHaveTextContent(said);
      expect(screen.queryByRole("button", { name: /Reload/ })).toBeNull();
      answer = 200;
      await seconds(15);
      expect(notices()).toHaveLength(0);
    },
  );

  it("keeps to the plain notice once no stream is open", async () => {
    over("http:");
    stream.readyState = 0;
    open();
    answer = "silence";
    wait();
    await seconds(70);
    expect(notices()[0]).toHaveTextContent(AWAY);
  });

  // Found by a review on 1 Jan 2027: a network path that goes away leaves the stream open, and it only stays silent.
  it.each([
    ["http:", AWAY],
    ["https:", SAID],
  ])(
    "says nothing of agents at work over %s while the stream is silent, and offers the reload",
    async (protocol, said) => {
      over(protocol);
      open();
      answer = "silence";
      wait();
      await seconds(70);
      expect(notices()[0]).toHaveTextContent(said);
      expect(notices()[0]).not.toHaveTextContent(/go on working/);
      expect(screen.getByRole("button", { name: /Reload/ })).toBeVisible();
    },
  );

  // Found by a review on 1 Jan 2027: a command without output, or a model that thinks unseen, sends the page nothing.
  it("goes on saying so while the task is quiet and only the server's sign of life comes", async () => {
    over("http:");
    open();
    answer = "silence";
    wait();
    await hears(70);
    for (let passed = 0; passed < 180; passed += 15) {
      stream.dispatchEvent(new MessageEvent("alive", { data: "1" }));
      await seconds(15);
      expect(notices()).toHaveLength(1);
      expect(notices()[0]).toHaveTextContent(WINDOWS);
    }
  });

  it("stops saying so once the stream has been silent for a minute, too", async () => {
    over("http:");
    open();
    answer = "silence";
    wait();
    await hears(70);
    expect(notices()[0]).toHaveTextContent(WINDOWS);
    await seconds(90);
    expect(notices()[0]).toHaveTextContent(AWAY);
  });

  it("calls what couldn't be loaded not loaded yet, not a server that can't be reached", async () => {
    over("http:");
    render(<ErrorMessage error={new ApiError(0, "timeout", "no answer")} />);
    open();
    answer = "silence";
    wait();
    await hears(70);
    expect(screen.getByText("Not loaded yet.")).toBeVisible();
    expect(document.body).not.toHaveTextContent(/could not be reached/);
  });
});
