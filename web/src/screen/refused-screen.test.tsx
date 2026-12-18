import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { deps, FakeSocket, socket } from "../test/screen-socket";

import { useScreen } from "./use-screen";

const SIGNED_IN = {} as Awaited<ReturnType<typeof api.me>>;
const opened = () => renderHook(() => useScreen("task-1", true, deps));
const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => {
  FakeSocket.opened = [];
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// WEB-U-636: a browser can't say why a socket was refused. The page asks for its session; the client sends a 401 to
// sign-in (transport.test.ts).
describe("WEB-U-636 a screen that is refused", () => {
  it("asks for the session when the socket never opened, at each try", async () => {
    const me = vi
      .spyOn(api, "me")
      .mockRejectedValue(new ApiError(401, "unauthorized", "refused"));
    opened();
    act(() => socket().shut(1006));
    expect(me).toHaveBeenCalledTimes(1);
    await later(1_500);
    expect(FakeSocket.opened).toHaveLength(2);
    act(() => socket().shut(1006));
    expect(me).toHaveBeenCalledTimes(2);
  });

  it("asks for the session when an open screen ends with the session, and dials again while still signed in", async () => {
    const me = vi.spyOn(api, "me").mockResolvedValue(SIGNED_IN);
    const { result } = opened();
    act(() => socket().open());
    act(() => socket().shut(4401, "unauthorized"));
    expect(me).toHaveBeenCalledTimes(1);
    expect(result.current.state.kind).toBe("reconnecting");
    await later(1_500);
    expect(FakeSocket.opened).toHaveLength(2);
    act(() => socket().open());
    expect(result.current.state.kind).toBe("watching");
  });

  it("asks nothing after a drop of an open screen, or a refusal that says why", () => {
    const me = vi.spyOn(api, "me").mockResolvedValue(SIGNED_IN);
    const { unmount } = opened();
    act(() => socket().open());
    act(() => socket().shut(1006));
    unmount();
    opened();
    act(() => socket().shut(4409, "sandbox_not_running"));
    expect(me).not.toHaveBeenCalled();
  });
});
