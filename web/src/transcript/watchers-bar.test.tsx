import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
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

  it("shows nothing while no watcher runs", () => {
    const { container } = render(
      <WatchersBar conversationId={TASK} watchers={[]} />,
    );
    expect(container).toBeEmptyDOMElement();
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
