import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { answered, live, unanswered } from "../api/reach";
import { LoadFailure } from "../settings/LoadFailure";

import { ErrorMessage } from "./ErrorMessage";
import { RetryButton } from "./RetryButton";

const reload = vi.fn();
const stream = Object.assign(new EventTarget(), { readyState: 2 });
/**
 * Requests that end on the network for `seconds`, one every 3 s, as the app's own asking makes them. An open stream goes on
 * bringing the server's sign of life.
 */
const cutFor = (seconds: number) =>
  act(() => {
    for (let at = 0; at <= seconds; at += 3) {
      unanswered();
      vi.advanceTimersByTime(3_000);
      if (stream.readyState === 1) stream.dispatchEvent(new Event("alive"));
    }
  });

beforeEach(() => {
  vi.useFakeTimers();
  const { href, origin, pathname, search } = window.location;
  vi.stubGlobal("location", { href, origin, pathname, search, reload });
  reload.mockClear();
});
afterEach(() => {
  act(() => answered());
  stream.readyState = 2;
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

// WEB-U-729 (the Product Owner's screen of 23 Dec 2026): where a person looks, "Try again" stood while no request of the
// page could ever get through; the reload was offered only at the page's far end.
describe("WEB-U-729 Reload stands where Try again can't help", () => {
  it.each([
    ["the server is lost", 12, 2],
    ["the browser cut the page off", 3, 1],
  ])("while %s", (_, seconds, readyState) => {
    stream.readyState = readyState;
    live(stream);
    const retry = vi.fn();
    render(<RetryButton onRetry={retry} />);
    const button = screen.getByRole("button", { name: "Try again" });
    button.focus();
    button.click();
    expect(retry).toHaveBeenCalledOnce();
    cutFor(seconds);
    // The same button with another word, so the keyboard stays on it.
    expect(button).toHaveTextContent("Reload the page");
    expect(button).toHaveFocus();
    button.click();
    expect(reload).toHaveBeenCalledOnce();
    expect(retry).toHaveBeenCalledOnce();
    act(() => answered());
    expect(button).toHaveTextContent("Try again");
    button.click();
    expect(retry).toHaveBeenCalledTimes(2);
  });

  it("not for a cut that a restart of the server makes", () => {
    render(<RetryButton onRetry={vi.fn()} />);
    cutFor(3);
    expect(screen.getByRole("button")).toHaveTextContent("Try again");
  });

  it("in a section that couldn't load, and its sentence doesn't ask to try again", () => {
    render(
      <>
        <ErrorMessage error={new ApiError(0, "network", "cut")} />
        <LoadFailure
          message="The models could not be loaded."
          onRetry={vi.fn()}
        />
      </>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(
      "The server could not be reached. Please try again.",
    );
    cutFor(12);
    expect(screen.getByRole("alert")).toHaveTextContent(
      /^The server could not be reached\.$/,
    );
    expect(
      screen.getByRole("button", { name: "Reload the page" }),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });
});
