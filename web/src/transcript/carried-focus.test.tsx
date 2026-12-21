import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, renderHook, screen } from "@testing-library/react";
import { useLayoutEffect, useState, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { useFirstMessage } from "../conversations/use-first-message";
import type { Conversation } from "../protocol/generated/api";

import {
  boxHasFocus,
  CARRY_MS,
  carriedFocusKey,
  focusFree,
  useArrivedFocus,
} from "./carried-focus";
import { Composer } from "./Composer";

const push = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ push }) }));
afterEach(() => {
  vi.restoreAllMocks();
  push.mockReset();
  document.body.innerHTML = "";
});

function wrapper(cache: QueryClient) {
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={cache}>{children}</QueryClientProvider>;
  };
}

const queued = { id: "run-1", status: "queued" } as const;
const composer = {
  run: queued,
  sandbox: "queued" as const,
  sending: false,
  cancelling: false,
  onSend: vi.fn(() => Promise.resolve(true)),
  onStop: vi.fn(() => Promise.resolve()),
};

// WEB-U-579, a task's first message (decided on 15 Dec 2026): New task's box hands its focus to the task page's box
// across the navigation the app makes, so a first message that waits for a slot or a start keeps the person's place.
// Only when the box had the focus at Enter and still has it once the message is sent; for one arrival only, so a
// reload, Back, a later visit or the box mounted again never pulls the focus; and only when nothing else took it.
describe("WEB-U-579 the focus carried from New task to the task page", () => {
  it("is carried only when the box had the focus at Enter and still has it once the message is sent", async () => {
    const conversation = { id: "c-1", title: "Inspect" } as Conversation;
    let during: "stay" | "leave" | "come" = "stay";
    vi.spyOn(api, "createConversation").mockReturnValue({
      execute: () => {
        // The person clicks elsewhere on the page while the task is made.
        if (during === "leave")
          (document.activeElement as HTMLElement | null)?.blur();
        // Or puts it in the box only now, after Enter.
        if (during === "come")
          screen.getByRole("textbox", { name: "Message" }).focus();
        return Promise.resolve(conversation);
      },
    } as never);
    vi.spyOn(api, "message").mockReturnValue({
      execute: () => Promise.resolve({ executionStatus: "queued" }),
    } as never);
    for (const [focused, moved, carried] of [
      [true, "stay", true],
      [false, "stay", false],
      [true, "leave", false],
      [false, "come", false],
    ] as const) {
      during = moved;
      const cache = new QueryClient();
      render(
        <div className="composer">
          <textarea aria-label="Message" />
        </div>,
      );
      if (focused) screen.getByRole("textbox", { name: "Message" }).focus();
      const { result } = renderHook(() => useFirstMessage("route", "tpl"), {
        wrapper: wrapper(cache),
      });
      await act(async () => {
        expect(await result.current.send("Wait for a free slot")).toBe(true);
      });
      expect(push).toHaveBeenLastCalledWith("/c/c-1", { scroll: false });
      const stamp = cache.getQueryData(carriedFocusKey("c-1"));
      expect(typeof stamp === "number").toBe(carried);
      document.body.innerHTML = "";
    }
  });

  it("knows the composer's box from any other field", () => {
    render(
      <>
        <div className="composer">
          <textarea aria-label="Message" />
        </div>
        <textarea aria-label="Notes" />
      </>,
    );
    expect(boxHasFocus()).toBe(false);
    screen.getByRole("textbox", { name: "Message" }).focus();
    expect(boxHasFocus()).toBe(true);
    screen.getByRole("textbox", { name: "Notes" }).focus();
    expect(boxHasFocus()).toBe(false);
  });

  it("may be taken only when the focus rests on the page", () => {
    render(<button type="button">Tasks</button>);
    expect(focusFree()).toBe(true);
    screen.getByRole("button", { name: "Tasks" }).focus();
    expect(focusFree()).toBe(false);
  });

  it("is read once: the task page takes it, and a later visit doesn't", () => {
    const cache = new QueryClient();
    cache.setQueryData(carriedFocusKey("c-1"), Date.now());
    const first = renderHook(() => useArrivedFocus("c-1"), {
      wrapper: wrapper(cache),
    });
    expect(first.result.current.arrived).toBe(true);
    expect(cache.getQueryData(carriedFocusKey("c-1"))).toBeUndefined();
    first.unmount();
    const later = renderHook(() => useArrivedFocus("c-1"), {
      wrapper: wrapper(cache),
    });
    expect(later.result.current.arrived).toBe(false);
  });

  it("is used once: the box mounted again on the same page takes no focus", () => {
    const cache = new QueryClient();
    cache.setQueryData(carriedFocusKey("c-1"), Date.now());
    const { result } = renderHook(() => useArrivedFocus("c-1"), {
      wrapper: wrapper(cache),
    });
    expect(result.current.arrived).toBe(true);
    act(() => result.current.used());
    expect(result.current.arrived).toBe(false);
  });

  it("is left alone when it is older than the arrival it was set for", () => {
    const cache = new QueryClient();
    cache.setQueryData(carriedFocusKey("c-1"), Date.now() - CARRY_MS - 1);
    const { result } = renderHook(() => useArrivedFocus("c-1"), {
      wrapper: wrapper(cache),
    });
    expect(result.current.arrived).toBe(false);
    expect(cache.getQueryData(carriedFocusKey("c-1"))).toBeUndefined();
  });

  /** The task page's part: the arrival, until the box has used it. */
  function Arrival({ used = () => {} }: { used?: () => void }) {
    const [arrived, setArrived] = useState(true);
    return (
      <Composer
        {...composer}
        focusOnArrival={arrived}
        onArrived={() => {
          used();
          setArrived(false);
        }}
      />
    );
  }

  it("puts the focus in the arriving box while the task waits, read-only and saying why", () => {
    const used = vi.fn();
    render(<Arrival used={used} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(input).toHaveFocus();
    expect(input).not.toBeDisabled();
    expect(input).toHaveAttribute("readonly");
    expect(input).toHaveAttribute("aria-disabled", "true");
    expect(used).toHaveBeenCalledTimes(1);
  });

  it("leaves the focus where the person put it during the navigation", () => {
    render(<button type="button">Tasks</button>);
    screen.getByRole("button", { name: "Tasks" }).focus();
    const used = vi.fn();
    render(<Arrival used={used} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(screen.getByRole("button", { name: "Tasks" })).toHaveFocus();
    expect(input).not.toHaveFocus();
    expect(input).toBeDisabled();
    expect(input).not.toHaveAttribute("aria-disabled");
    expect(used).toHaveBeenCalledTimes(1);
  });

  it("leaves the focus where the person put it after the page rendered, before the box's effect", () => {
    // A layout effect runs at the commit, before the box's own effect: the focus moves in between.
    function Elsewhere() {
      useLayoutEffect(() => {
        document.querySelector<HTMLButtonElement>("#elsewhere")?.focus();
      }, []);
      return (
        <button id="elsewhere" type="button">
          Tasks
        </button>
      );
    }
    render(
      <>
        <Arrival />
        <Elsewhere />
      </>,
    );
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(screen.getByRole("button", { name: "Tasks" })).toHaveFocus();
    expect(input).not.toHaveFocus();
    expect(input).toBeDisabled();
  });

  it("takes no focus without it", () => {
    render(<Composer {...composer} />);
    const input = screen.getByRole("textbox", { name: "Message" });
    expect(input).not.toHaveFocus();
    expect(input).toBeDisabled();
  });
});

// TEST: WEB-U-590
// WEB-U-590 (decided on 15 Dec 2026, WEB-U-273's rule): the task page asks the composer's box for the focus through the
// same arrival when a focused waiting message's Cancel or Retry goes; the ask is for that task only, so a page that moved
// to another task (or back) never pulls the focus with it, and never on a touch screen.
describe("WEB-U-590 the task page's own request for the box's focus", () => {
  it("is for the task that asked, and is gone once the page shows another", () => {
    const cache = new QueryClient();
    const { result, rerender } = renderHook(
      ({ id }: { id: string }) => useArrivedFocus(id),
      { wrapper: wrapper(cache), initialProps: { id: "c-1" } },
    );
    expect(result.current.arrived).toBe(false);
    act(() => result.current.request());
    expect(result.current.arrived).toBe(true);
    act(() => result.current.used());
    expect(result.current.arrived).toBe(false);
    // Asked, then the page moved on before the box took it: not there, and not back on the first task either.
    act(() => result.current.request());
    rerender({ id: "c-2" });
    expect(result.current.arrived).toBe(false);
    rerender({ id: "c-1" });
    expect(result.current.arrived).toBe(false);
    // A control of the first task that goes as the page moves on asks with that task's request: none is made here.
    const asked = result.current.request;
    rerender({ id: "c-2" });
    act(() => asked());
    expect(result.current.arrived).toBe(false);
  });

  it("isn't made on a touch screen", () => {
    vi.stubGlobal(
      "matchMedia",
      (query: string) =>
        ({
          matches: query === "(pointer: coarse)",
          media: query,
          addEventListener: () => undefined,
          removeEventListener: () => undefined,
        }) as unknown as MediaQueryList,
    );
    try {
      const { result } = renderHook(() => useArrivedFocus("c-1"), {
        wrapper: wrapper(new QueryClient()),
      });
      act(() => result.current.request());
      expect(result.current.arrived).toBe(false);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
