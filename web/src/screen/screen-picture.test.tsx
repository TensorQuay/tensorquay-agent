// The Screen panel's picture and what it offers: before its first frame, Live and Replay, typing (split from
// screen.test.tsx under the length limit).
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  clients,
  control,
  FakeScreenClient,
  FakeSocket,
  socket,
} from "../test/screen-socket";

beforeEach(() => {
  FakeSocket.opened = [];
});
afterEach(() => {
  vi.useRealTimers();
});

vi.mock("@novnc/novnc", () => ({ default: FakeScreenClient }));
vi.mock("../api/stream", () => ({
  openScreenSocket: (path: string) => new FakeSocket(path),
}));

/** The screen client has loaded and connected (noVNC's `connect`), so a grant can give it input. */
async function connected() {
  await vi.waitFor(() => expect(clients.length).toBeGreaterThan(0));
  await act(async () => {
    await Promise.resolve();
  });
}

describe("WEB-U-477 the picture before its first frame", () => {
  beforeEach(() => {
    clients.length = 0;
    FakeScreenClient.autoConnect = true;
  });

  it("shows the panel's own surface, not the client's dark backdrop, until the desktop's first frame", async () => {
    // noVNC paints its own dark grey behind the picture from its connect until the first framebuffer update, about a
    // second with x11vnc's first poll: a dark box over a desktop whose bare root is white by design (brief 112's
    // diagnostic of the kept case, 16 Nov 2026). The panel's surface shows instead, in either theme.
    const { ScreenPanel } = await import("./ScreenPanel");
    render(<ScreenPanel conversationId="task-1" working />);
    await act(async () => {
      socket().open();
      await Promise.resolve();
    });
    await connected();
    expect(clients[0]?.background).toBe("transparent");
  });
});

describe("WEB-U-247 Live and Replay", () => {
  const kept = [
    {
      id: "c-1",
      runId: "run-1",
      label: "Clicked “Save”",
      captures: [
        {
          phase: "after" as const,
          id: "a1",
          width: 1280,
          height: 800,
          marked: false,
        },
      ],
    },
  ];

  it("offers Replay beside Live while the desktop runs", async () => {
    const { ScreenPanel } = await import("./ScreenPanel");
    render(
      <ScreenPanel
        conversationId="task-1"
        working={false}
        steps={kept}
        runStarts={{ "run-1": "2026-10-05T09:00:00Z" }}
      />,
    );
    act(() => socket().open());
    const mode = screen.getByRole("group", { name: "Show" });
    expect(within(mode).getByRole("button", { name: "Live" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    fireEvent.click(within(mode).getByRole("button", { name: "Replay" }));
    expect(screen.getByText("Step 1 of 1 · Clicked “Save”")).toBeVisible();
    fireEvent.click(within(mode).getByRole("button", { name: "Live" }));
    expect(
      screen.getByRole("img", { name: "The agent's desktop, live" }),
    ).toBeVisible();
  });

  // WEB-U-713: also when it is stopping, so its last picture stays in view.
  it.each(["sandbox_not_running", "sandbox_stopping"])(
    "shows only the replay, with no switch, once the desktop isn't running (%s)",
    async (reason) => {
      const { ScreenPanel } = await import("./ScreenPanel");
      render(
        <ScreenPanel conversationId="task-1" working={false} steps={kept} />,
      );
      act(() => socket().shut(4409, reason));
      expect(screen.queryByRole("group", { name: "Show" })).toBeNull();
      expect(screen.getByText("Step 1 of 1 · Clicked “Save”")).toBeVisible();
    },
  );
});

// TEST: WEB-U-329
describe("WEB-U-329 typing is offered only once the desktop takes it", () => {
  beforeEach(() => {
    clients.length = 0;
    FakeScreenClient.autoConnect = true;
  });

  it("gives input to a client that loaded after the grant", async () => {
    // A page that takes over at once: control arrives before the screen client has loaded (c16, 12 Oct 2026: the
    // picture stayed view-only under "You have control", and nothing typed reached the desktop).
    const { ScreenPanel } = await import("./ScreenPanel");
    render(<ScreenPanel conversationId="task-1" working={false} />);
    act(() => socket().open());
    fireEvent.click(screen.getByRole("button", { name: "Take over" }));
    act(() => socket().frame(control("you")));
    await connected();
    expect(clients[0]?.viewOnly).toBe(false);
    expect(clients[0]?.focus).toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent(
      "You have control. When you're done, hand back, then send a message to let the agent carry on.",
    );
  });

  it("says it is connecting, not in control, until the client takes input", async () => {
    FakeScreenClient.autoConnect = false;
    const { ScreenPanel } = await import("./ScreenPanel");
    render(<ScreenPanel conversationId="task-1" working={false} />);
    act(() => socket().open());
    await vi.waitFor(() => expect(clients).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Take over" }));
    act(() => socket().frame(control("you")));
    // Granted, but the client hasn't connected: no keys, no typing offered; Hand back is still there.
    expect(screen.getByRole("status")).toHaveTextContent(
      "Connecting to the desktop…",
    );
    expect(clients[0]?.viewOnly).toBe(true);
    expect(clients[0]?.focus).not.toHaveBeenCalled();
    expect(screen.queryByRole("application")).toBeNull();
    expect(screen.getByRole("button", { name: "Hand back" })).toBeVisible();
    act(() => clients[0]?.emit("connect"));
    expect(clients[0]?.viewOnly).toBe(false);
    expect(
      screen.getByRole("application", {
        name: "The agent's desktop, live, you have control",
      }),
    ).toBeInTheDocument();
    // The client drops (a reconnect): typing is withdrawn until it connects again.
    act(() => clients[0]?.emit("disconnect"));
    expect(clients[0]?.viewOnly).toBe(true);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Connecting to the desktop…",
    );
  });
});
