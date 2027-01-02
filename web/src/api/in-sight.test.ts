import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { REST_AFTER_MS, whileInSight } from "./in-sight";

let seen: DocumentVisibilityState = "visible";
const look = (state: DocumentVisibilityState) => {
  seen = state;
  document.dispatchEvent(new Event("visibilitychange"));
};
const rest = vi.fn();
const wake = vi.fn();
let stop = () => {};
const start = () => {
  stop = whileInSight(rest, wake);
};

beforeEach(() => {
  vi.useFakeTimers();
  seen = "visible";
  vi.spyOn(document, "visibilityState", "get").mockImplementation(() => seen);
});
afterEach(() => {
  stop();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  rest.mockClear();
  wake.mockClear();
});

// The Product Owner's screen of 1 Jan 2027: the chat went on, while the sidebar said that the server couldn't be reached.
// Over plain HTTP a browser keeps six connections to one address, and each window with a task kept one for good.
describe("WEB-U-960 a page out of sight lets go of its connection over plain HTTP", () => {
  it("rests after a while out of sight, and wakes when it is looked at", () => {
    start();
    look("hidden");
    vi.advanceTimersByTime(REST_AFTER_MS - 1);
    expect(rest).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(rest).toHaveBeenCalledOnce();
    expect(wake).not.toHaveBeenCalled();
    look("visible");
    expect(wake).toHaveBeenCalledOnce();
    look("hidden");
    vi.advanceTimersByTime(REST_AFTER_MS);
    expect(rest).toHaveBeenCalledTimes(2);
  });

  it("stays as it is for a short look elsewhere", () => {
    start();
    look("hidden");
    vi.advanceTimersByTime(REST_AFTER_MS - 1);
    look("visible");
    vi.advanceTimersByTime(10 * REST_AFTER_MS);
    expect(rest).not.toHaveBeenCalled();
    expect(wake).not.toHaveBeenCalled();
  });

  it("rests too when it was opened out of sight, as a tab in the background is", () => {
    seen = "hidden";
    start();
    vi.advanceTimersByTime(REST_AFTER_MS);
    expect(rest).toHaveBeenCalledOnce();
  });

  it("never rests over HTTPS, where all windows share one connection", () => {
    vi.stubGlobal("location", { protocol: "https:" });
    start();
    look("hidden");
    vi.advanceTimersByTime(10 * REST_AFTER_MS);
    expect(rest).not.toHaveBeenCalled();
  });

  it("does nothing more once its page is gone", () => {
    start();
    look("hidden");
    stop();
    vi.advanceTimersByTime(REST_AFTER_MS);
    look("visible");
    expect(rest).not.toHaveBeenCalled();
    expect(wake).not.toHaveBeenCalled();
  });
});
