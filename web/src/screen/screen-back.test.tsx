import { act, render, renderHook, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  clients,
  control,
  deps,
  FakeScreenClient,
  FakeSocket,
  socket,
} from "../test/screen-socket";

import { useScreen } from "./use-screen";

vi.mock("@novnc/novnc", () => ({ default: FakeScreenClient }));
vi.mock("../api/stream", () => ({
  openScreenSocket: (path: string) => new FakeSocket(path),
}));

beforeEach(() => {
  FakeSocket.opened = [];
});

// WEB-U-725 (GW-I-502, WEB-E2E-204): a held desktop's screen that comes back is another connection of the screen's own
// protocol on the same socket, so a new channel takes the socket over, and its client begins anew.
describe("WEB-U-725 a screen that came back, on the same socket", () => {
  const back = JSON.stringify({ type: "screen_back" });
  const ready = JSON.stringify({ type: "screen_ready" });
  const bytes = (...values: number[]) => new Uint8Array(values).buffer;

  it("answers that it is ready, and gives the new server's bytes to the new channel only", async () => {
    const { result } = renderHook(() => useScreen("task-1", true, deps));
    act(() => socket().open());
    act(() => socket().frame(control("you")));
    const old = result.current.channel;
    if (!old) throw new Error("no channel");
    const heard: number[][] = [[], []];
    const into = (at: number) => (event: MessageEvent) =>
      heard[at]?.push(...new Uint8Array(event.data as ArrayBuffer));
    old.onmessage = into(0);
    act(() => socket().frame(bytes(1)));
    act(() => socket().frame(back));
    const next = result.current.channel;
    if (!next || next === old) throw new Error("no channel of its own");
    expect(old.follows).toBe(false);
    expect(next.follows).toBe(true);
    expect(socket().sent).toEqual([ready]);
    // What comes before its client attaches is held for it; the old client hears nothing more.
    act(() => socket().frame(bytes(2)));
    next.onmessage = into(1);
    await Promise.resolve();
    act(() => socket().frame(bytes(3)));
    expect(heard).toEqual([[1], [2, 3]]);
    // Control is kept, on the one socket.
    expect(result.current.state.kind).toBe("control");
    expect(FakeSocket.opened).toHaveLength(1);
  });

  it("lets the old client end without closing the socket, or sending on it", async () => {
    const { result } = renderHook(() => useScreen("task-1", true, deps));
    act(() => socket().open());
    const old = result.current.channel;
    act(() => socket().frame(back));
    const next = result.current.channel;
    if (!old || !next) throw new Error("no channel");
    const closed: string[] = [];
    old.onclose = () => closed.push("old");
    next.onclose = () => closed.push("next");
    old.send(bytes(9));
    old.close();
    expect(socket().readyState).toBe(WebSocket.OPEN);
    expect(socket().sent).toEqual([ready]);
    await Promise.resolve();
    expect(closed).toEqual(["old"]);
    act(() => socket().shut(1006));
    expect(closed).toEqual(["old", "next"]);
  });

  it("begins anew each time the screen comes back", () => {
    const { result } = renderHook(() => useScreen("task-1", true, deps));
    act(() => socket().open());
    const channels = [result.current.channel];
    for (let time = 0; time < 2; time += 1) {
      act(() => socket().frame(back));
      channels.push(result.current.channel);
    }
    expect(new Set(channels).size).toBe(3);
    expect(socket().sent).toEqual([ready, ready]);
  });
});

describe("WEB-U-725 the panel on a screen that came back", () => {
  beforeEach(() => {
    clients.length = 0;
    FakeScreenClient.autoConnect = true;
  });

  /** The panel beside a composer, its person in control, then the screen away and back with a new client on it. */
  async function away() {
    const { ScreenPanel } = await import("./ScreenPanel");
    render(
      <>
        <textarea aria-label="Message" />
        <ScreenPanel conversationId="task-1" working={false} />
      </>,
    );
    act(() => socket().open());
    await vi.waitFor(() => expect(clients).toHaveLength(1));
    await act(async () => {
      await Promise.resolve();
    });
    act(() => socket().frame(control("you")));
    expect(clients[0]?.viewOnly).toBe(false);
    act(() =>
      socket().frame(
        JSON.stringify({ type: "control", holder: "you", reconnecting: true }),
      ),
    );
  }
  /** The screen comes back `times` times, each with a client of its own. */
  async function back(times = 1) {
    for (let time = 0; time < times; time += 1) {
      const before = clients.length;
      act(() => socket().frame(JSON.stringify({ type: "screen_back" })));
      act(() => socket().frame(control("you")));
      await vi.waitFor(() => expect(clients).toHaveLength(before + 1));
    }
  }
  const status = () => screen.getAllByRole("status")[0];
  const picture = () => {
    const shown = document.querySelector<HTMLElement>(".screen-picture");
    if (!shown) throw new Error("no picture");
    return shown;
  };
  /** The client's canvas, as noVNC puts it into the picture; `drawn` names its frame, and none means it drew nothing. */
  function canvas(drawn?: string) {
    const made = document.createElement("canvas");
    made.tabIndex = -1;
    made.getContext = vi.fn(() => ({
      getImageData: () => ({ data: [0, 0, 0, drawn ? 255 : 0] }),
    })) as unknown as typeof made.getContext;
    made.toDataURL = () => `data:image/png;base64,${drawn ?? "clear"}`;
    picture().replaceChildren(made);
    return made;
  }

  it("gives the new client the picture and the keys, control kept", async () => {
    await away();
    canvas("AAAA").focus();
    FakeScreenClient.autoConnect = false;
    await back();
    expect(clients[0]?.disconnect).toHaveBeenCalledOnce();
    // Until the new client connects: still reconnecting, control kept, and the picture as last seen.
    expect(status()).toHaveTextContent("You keep control.");
    expect(clients[1]?.viewOnly).toBe(true);
    expect(picture()).not.toHaveAttribute("data-empty");
    expect(picture().style.backgroundImage).toContain("AAAA");
    expect(screen.queryByRole("button", { name: "Take over" })).toBeNull();
    act(() => clients[1]?.emit("connect"));
    expect(clients[1]?.viewOnly).toBe(false);
    expect(clients[1]?.focus).toHaveBeenCalledOnce();
    expect(status()).not.toHaveTextContent("You keep control.");
    expect(screen.getByRole("button", { name: "Hand back" })).toBeVisible();
    expect(FakeSocket.opened).toHaveLength(1);
  });

  it("keeps the last picture and the keys through a client that never drew or connected", async () => {
    await away();
    canvas("AAAA").focus();
    FakeScreenClient.autoConnect = false;
    await back();
    canvas();
    await back();
    expect(picture().style.backgroundImage).toContain("AAAA");
    act(() => clients[2]?.emit("connect"));
    expect(clients[2]?.focus).toHaveBeenCalledOnce();
    // One that drew leaves its own picture; a new socket begins with none.
    canvas("BBBB");
    await back();
    expect(picture().style.backgroundImage).toContain("BBBB");
    act(() => socket().shut(1006));
    expect(picture().style.backgroundImage).toBe("");
  });

  it("leaves the keyboard in a message the person is writing", async () => {
    await away();
    const message = screen.getByRole("textbox", { name: "Message" });
    message.focus();
    await back();
    await vi.waitFor(() => expect(clients[1]?.viewOnly).toBe(false));
    expect(clients[1]?.focus).not.toHaveBeenCalled();
    expect(message).toHaveFocus();
  });

  it("leaves it to a message begun before the new client connects", async () => {
    await away();
    canvas("AAAA").focus();
    FakeScreenClient.autoConnect = false;
    await back();
    const message = screen.getByRole("textbox", { name: "Message" });
    message.focus();
    act(() => clients[1]?.emit("connect"));
    expect(clients[1]?.viewOnly).toBe(false);
    expect(clients[1]?.focus).not.toHaveBeenCalled();
    expect(message).toHaveFocus();
  });

  it("leaves it on Hand back once the person has moved there", async () => {
    await away();
    canvas("AAAA").focus();
    FakeScreenClient.autoConnect = false;
    await back();
    const button = screen.getByRole("button", { name: "Hand back" });
    button.focus();
    act(() => clients[1]?.emit("connect"));
    expect(clients[1]?.viewOnly).toBe(false);
    expect(clients[1]?.focus).not.toHaveBeenCalled();
    expect(button).toHaveFocus();
  });

  it("doesn't take it back once the person left the desktop, until they take over again", async () => {
    await away();
    // Escape twice left the keyboard on the page.
    canvas("AAAA");
    expect(document.body).toHaveFocus();
    await back(2);
    await vi.waitFor(() => expect(clients[2]?.viewOnly).toBe(false));
    expect(clients[1]?.focus).not.toHaveBeenCalled();
    expect(clients[2]?.focus).not.toHaveBeenCalled();
    act(() => socket().frame(control("none")));
    act(() => socket().frame(control("you")));
    expect(clients[2]?.focus).toHaveBeenCalledOnce();
  });
});
