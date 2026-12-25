import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { answered, unanswered } from "../api/reach";
import { RetryButton } from "../ui/RetryButton";
import { Toast } from "../ui/Toast";

import { LostBand } from "./LostBand";
import { Unreachable } from "./Unreachable";

const lose = () =>
  act(() => {
    for (let ask = 0; ask < 4; ask += 1) {
      unanswered();
      vi.advanceTimersByTime(3_000);
    }
  });
const band = () => screen.getByRole("alert");
const reloads = () =>
  screen.queryAllByRole("button", { name: "Reload the page" });

/** The app's shell, with or without a task's header, as the pages make it. */
function App({ task }: { task: boolean }) {
  return (
    <QueryClientProvider client={new QueryClient()}>
      <Unreachable />
      <main>{task && <LostBand under="header" />}</main>
      <RetryButton onRetry={vi.fn()} />
      <Toast />
    </QueryClientProvider>
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal(
    "fetch",
    vi.fn(() => Promise.reject(new TypeError("Failed to fetch"))),
  );
});
afterEach(async () => {
  act(() => answered());
  cleanup();
  // What its queries still had to say is said on this test's clock.
  await vi.advanceTimersByTimeAsync(1000);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

// WEB-U-750 (decided on 24 Dec 2026): the lasting notice lay over the message box and the account's name.
describe("WEB-U-750 the lasting notice is a band in the page", () => {
  it("under a task's header, once, and never among the notifications", () => {
    render(<App task />);
    lose();
    expect(within(screen.getByRole("main")).getByRole("alert")).toBe(band());
    expect(
      within(screen.getByRole("region", { name: "Notifications" })).queryByRole(
        "alert",
      ),
    ).toBeNull();
  });

  it("at the top of the main area on a page without one, and moves with the page", () => {
    const shown = render(<App task={false} />);
    lose();
    const main = screen.getByRole("main");
    expect(within(main).queryByRole("alert")).toBeNull();
    expect(
      band().compareDocumentPosition(main) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    shown.rerender(<App task />);
    expect(within(main).getByRole("alert")).toBe(band());
    shown.rerender(<App task={false} />);
    expect(within(main).queryByRole("alert")).toBeNull();
    expect(band()).toBeVisible();
  });

  it("stays closed on every page until the server has answered", () => {
    const shown = render(<App task />);
    lose();
    act(() => screen.getByRole("button", { name: /^Dismiss/ }).click());
    expect(screen.queryByRole("alert")).toBeNull();
    shown.rerender(<App task={false} />);
    expect(screen.queryByRole("alert")).toBeNull();
    act(() => answered());
    lose();
    expect(band()).toBeVisible();
  });

  it("takes the keyboard from a button it stands for, and gives it back", async () => {
    render(<App task />);
    const retry = screen.getByRole("button", { name: "Try again" });
    retry.focus();
    lose();
    expect(
      within(band()).getByRole("button", { name: "Reload the page" }),
    ).toHaveFocus();
    // Both are drawn here, as a unit test has no stylesheet: the page hides the one below (WEB-E2E-242).
    expect(reloads()).toHaveLength(2);
    await act(async () => {
      screen.getByRole("button", { name: /^Dismiss/ }).focus();
      screen.getByRole("button", { name: /^Dismiss/ }).click();
      await Promise.resolve();
    });
    expect(retry).toHaveFocus();
  });

  it("leaves the keyboard where it is otherwise", () => {
    render(
      <>
        <input aria-label="Box" />
        <App task />
      </>,
    );
    screen.getByRole("textbox").focus();
    lose();
    expect(screen.getByRole("textbox")).toHaveFocus();
  });
});
