import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { stays } from "../api/stay";
import { Transport } from "../api/transport";
import {
  control,
  deps,
  FakeScreenClient,
  FakeSocket,
  socket,
} from "../test/screen-socket";

import { ScreenPanel } from "./ScreenPanel";
import { useScreen } from "./use-screen";

const leave = vi.hoisted(() => vi.fn());
vi.mock("../unsent/boxes", async (original) => ({
  ...(await original<typeof import("../unsent/boxes")>()),
  leaveForSignIn: leave,
}));
vi.mock("@novnc/novnc", () => ({ default: FakeScreenClient }));
vi.mock("../api/stream", () => ({
  openScreenSocket: (path: string) => new FakeSocket(path),
}));

const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const opened = () => renderHook(() => useScreen("task-1", true, deps));
/** This tab holds the desktop. */
const takesOver = () =>
  act(() => {
    socket().open();
    socket().frame(control("you"));
  });

/** A request answered 401: whether the page went to sign-in for it. */
async function refused(): Promise<boolean> {
  const redirect = vi.fn();
  const client = new Transport({
    fetch: () =>
      Promise.resolve(
        new Response(
          '{"error":{"code":"unauthorized","message":"Sign in required"}}',
          { status: 401, headers: { "content-type": "application/json" } },
        ),
      ),
    redirect,
    currentPath: () => "/c/task-1",
    sleep: () => Promise.resolve(),
    stays,
  });
  await expect(
    client.request("conversations", (value) => value),
  ).rejects.toMatchObject({ status: 401 });
  return redirect.mock.calls.length > 0;
}

beforeEach(() => {
  FakeSocket.opened = [];
  leave.mockClear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("WEB-U-779 a held desktop and the person's sign-in", () => {
  it("never leaves for sign-in by itself while this tab holds the desktop, and does again after", async () => {
    const { unmount } = opened();
    act(() => socket().open());
    expect(await refused()).toBe(true);
    act(() => socket().frame(control("you")));
    expect(await refused()).toBe(false);
    act(() => socket().frame(control("none")));
    expect(await refused()).toBe(true);
    // Another tab of theirs holds it: this one may leave.
    act(() => socket().frame(control("other")));
    expect(await refused()).toBe(true);
    // The panel closed while holding, which hands back.
    act(() => socket().frame(control("you")));
    unmount();
    expect(await refused()).toBe(true);
  });

  it("stays when the sign-in was taken away, dials no more and asks nothing", async () => {
    const me = vi.spyOn(api, "me");
    const { result } = opened();
    takesOver();
    act(() => socket().shut(4401, "unauthorized"));
    expect(result.current.state.kind).toBe("signedOut");
    expect(await refused()).toBe(false);
    await later(120_000);
    expect(FakeSocket.opened).toHaveLength(1);
    expect(me).not.toHaveBeenCalled();
  });

  it("says why the desktop was handed back, with the way to sign in", () => {
    window.history.replaceState(null, "", "/c/task-1?panel=screen");
    render(<ScreenPanel conversationId="task-1" working={false} />);
    takesOver();
    act(() => socket().shut(4401, "unauthorized"));
    expect(screen.getByRole("status")).toHaveTextContent(
      "You were signed out, so the desktop was handed back. The text you were writing is kept.",
    );
    for (const name of ["Take over", "Hand back"])
      expect(screen.queryByRole("button", { name })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(leave).toHaveBeenCalledExactlyOnceWith(
      `/login?next=${encodeURIComponent("/c/task-1?panel=screen")}`,
      "me",
    );
  });
});
