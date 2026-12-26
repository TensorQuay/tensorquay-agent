import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { answered, unanswered } from "../api/reach";
import { frame } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { useWatchers } from "./use-watchers";
import { WatchersBar } from "./WatchersBar";

const TASK = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6c";
const RUNNING = [
  {
    id: "w1",
    command: "python3 watch_chat.py",
    started_at: "2026-12-12T10:00:00Z",
  },
  { id: "w2", command: "tail -f app.log", started_at: "2026-12-12T10:01:00Z" },
];

function stopSpy(execute: () => Promise<void>) {
  vi.restoreAllMocks();
  return vi
    .spyOn(api, "stopWatchers")
    .mockReturnValue({ execute } as unknown as ReturnType<
      typeof api.stopWatchers
    >);
}

function Probe({ version, ever = true }: { version: string; ever?: boolean }) {
  const watchers = useWatchers(TASK, version, ever);
  return <p>{watchers.map((watcher) => watcher.id).join(",")}</p>;
}

// WEB-U-570 (ADR-0042): the task's header says what its watchers watch, "Watching: N" with their commands, and Stop
// watchers stops them all; the list is read again whenever a watcher starts or ends, or the sandbox changes.
describe("WEB-U-570 the watchers bar", () => {
  it("counts the watcher notices it has seen", () => {
    let state = emptyTranscript();
    expect(state.watcherEvents).toBe(0);
    state = apply(
      state,
      frame(1, { type: "watcher.started", watcher: "w1", command: "watch" }),
    );
    state = apply(
      state,
      frame(2, {
        type: "watcher.ended",
        watcher: "w1",
        reason: "stopped_by_agent",
      }),
    );
    expect(state.watcherEvents).toBe(2);
  });

  // WEB-U-745 (18.6.1): a sandbox lost while the server was away takes its watchers without a notice, and the page comes
  // back to a sandbox as ready as the last. What it does get is the watcher's own last message, its end told: the list
  // is read again for it, or the page went on saying "Watching" until a reload.
  it("WEB-U-745 counts a watcher's message as a reason to read the list again, not a person's", () => {
    const started = apply(
      emptyTranscript(),
      frame(1, { type: "watcher.started", watcher: "w1", command: "watch" }),
    );
    const told = apply(
      started,
      frame(2, {
        type: "message.user",
        text: "Ended: its sandbox is gone.",
        attachments: [],
        origin: { kind: "watcher", watcher: "w1" },
      }),
    );
    expect(told.watcherEvents).toBe(started.watcherEvents + 1);
    const typed = apply(
      told,
      frame(3, { type: "message.user", text: "Thanks", attachments: [] }),
    );
    expect(typed.watcherEvents).toBe(told.watcherEvents);
  });

  it("shows nothing while no watcher runs", () => {
    const { container } = render(
      <WatchersBar conversationId={TASK} watchers={[]} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  // WEB-U-729: the owner's screen of 23 Dec 2026, "Try again" beside a button that could never work.
  it("offers the reload in place of Stop watchers once the page can't reach the server", async () => {
    vi.useFakeTimers();
    const reload = vi.fn();
    const { href, origin, pathname, search } = window.location;
    vi.stubGlobal("location", { href, origin, pathname, search, reload });
    try {
      stopSpy(vi.fn().mockRejectedValue(new Error("network")));
      render(<WatchersBar conversationId={TASK} watchers={RUNNING} />);
      fireEvent.click(screen.getByRole("button", { name: "Stop watchers" }));
      await act(() => vi.advanceTimersByTimeAsync(0));
      expect(screen.getByRole("alert")).toHaveTextContent(
        "The watchers weren’t stopped. Try again.",
      );
      act(() => {
        for (let ask = 0; ask < 4; ask += 1) {
          unanswered();
          vi.advanceTimersByTime(3_000);
        }
      });
      expect(screen.getByRole("alert")).toHaveTextContent(
        /^The watchers weren’t stopped\.$/,
      );
      expect(
        screen.queryByRole("button", { name: "Stop watchers" }),
      ).toBeNull();
      fireEvent.click(screen.getByRole("button", { name: "Reload the page" }));
      expect(reload).toHaveBeenCalledOnce();
      act(() => answered());
      expect(
        screen.getByRole("button", { name: "Stop watchers" }),
      ).toBeVisible();
    } finally {
      act(() => answered());
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it("says what runs and stops every watcher", async () => {
    const execute = vi.fn().mockResolvedValue(undefined);
    const request = stopSpy(execute);
    const shown = render(
      <WatchersBar conversationId={TASK} watchers={RUNNING} />,
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      "Watching: 2 · python3 watch_chat.py, tail -f app.log",
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop watchers" }));
    expect(await screen.findByText("Stopping watchers…")).toBeVisible();
    expect(request).toHaveBeenCalledExactlyOnceWith(TASK);
    expect(execute).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", { name: "Stop watchers" })).toBeNull();
    // Their ends arrive as notices; the list read again is empty.
    shown.rerender(<WatchersBar conversationId={TASK} watchers={[]} />);
    expect(shown.container).toBeEmptyDOMElement();
  });

  it("says when the stop didn't go, and offers it again", async () => {
    stopSpy(vi.fn().mockRejectedValue(new Error("offline")));
    render(
      <WatchersBar conversationId={TASK} watchers={RUNNING.slice(0, 1)} />,
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      "Watching: 1 · python3 watch_chat.py",
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop watchers" }));
    expect(
      await screen.findByText("The watchers weren’t stopped. Try again."),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Stop watchers" })).toBeEnabled();
  });

  it("reads the list again when the version changes", async () => {
    vi.restoreAllMocks();
    const read = vi
      .spyOn(api, "watchers")
      .mockResolvedValueOnce({ watchers: RUNNING })
      .mockResolvedValueOnce({ watchers: RUNNING.slice(1) });
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    // A task that never had a watcher asks nothing.
    const shown = render(
      <QueryClientProvider client={cache}>
        <Probe version="0:ready" ever={false} />
      </QueryClientProvider>,
    );
    await act(async () => {});
    expect(read).not.toHaveBeenCalled();
    shown.rerender(
      <QueryClientProvider client={cache}>
        <Probe version="1:ready" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("w1,w2")).toBeVisible();
    shown.rerender(
      <QueryClientProvider client={cache}>
        <Probe version="2:ready" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("w2")).toBeVisible();
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => {});
  });

  // WEB-U-726: a lost sandbox's watchers end without a notice, so the page comes back to what it had seen before.
  it("reads the list again when a lost sandbox's successor is ready", async () => {
    vi.restoreAllMocks();
    const read = vi
      .spyOn(api, "watchers")
      .mockResolvedValueOnce({ watchers: RUNNING })
      .mockResolvedValue({ watchers: [] });
    const cache = new QueryClient();
    const page = (version: string) => (
      <QueryClientProvider client={cache}>
        <Probe version={version} />
      </QueryClientProvider>
    );
    const shown = render(page("1:ready"));
    expect(await screen.findByText("w1,w2")).toBeVisible();
    shown.rerender(page("1:starting"));
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    shown.rerender(page("1:ready"));
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(3));
    await vi.waitFor(() =>
      expect(screen.queryByText("w1,w2")).not.toBeInTheDocument(),
    );
  });
});

// Decided on 25 Dec 2026: a phone showed the count with as much of a shell command as fitted, and Stop watchers on a second
// line under it. That it is one line, and the tap itself, are measured in the browser (WEB-E2E-271).
describe("WEB-U-800 the watchers on a phone", () => {
  beforeEach(() => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === "(max-width: 767px)",
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }));
  });
  afterEach(() => vi.unstubAllGlobals());
  const commands = "python3 watch_chat.py, tail -f app.log";

  it("says the count alone, whose press shows the commands", () => {
    render(<WatchersBar conversationId={TASK} watchers={RUNNING} />);
    const words = screen.getByRole("button", { name: "Watching: 2" });
    // Read out as its description, so nobody has to open it to hear them.
    expect(words).toHaveAccessibleDescription(commands);
    const tip = () => document.querySelector(".action-tooltip");
    expect(tip()).toBeNull();
    fireEvent.click(words);
    expect(tip()).toHaveTextContent(commands);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(tip()).toBeNull();
  });

  it("stops them with the button beside it, which isn't part of the status", async () => {
    const request = stopSpy(vi.fn().mockResolvedValue(undefined));
    render(<WatchersBar conversationId={TASK} watchers={RUNNING} />);
    const stop = screen.getByRole("button", { name: "Stop watchers" });
    expect(screen.getByRole("status")).not.toContainElement(stop);
    fireEvent.click(stop);
    expect(await screen.findByText("Stopping watchers…")).toBeVisible();
    expect(request).toHaveBeenCalledExactlyOnceWith(TASK);
    expect(screen.getByRole("button", { name: "Watching: 2" })).toBeVisible();
  });
});
