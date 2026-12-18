import { afterEach, beforeEach, expect, it, vi } from "vitest";

import type { OpenBox } from "./boxes";

const keeps = vi.hoisted(() => ({ load: () => Promise.resolve() }));
vi.mock("./restore", async (original) => {
  await keeps.load();
  return original();
});

const UNSENT_KEY = "tensorquay-unsent";
const assign = vi.fn();
/** The module anew, with the open boxes of one page. */
async function page(...open: OpenBox[]) {
  const { leaveForSignIn, unsent } = await import("./boxes");
  open.forEach((one) => unsent.boxes.add(one));
  return leaveForSignIn;
}
const box: OpenBox = {
  name: "task:1",
  account: "ana",
  text: "Order 12 oak chairs.",
  setText: () => undefined,
  sending: null,
  files: false,
  showLost: () => undefined,
};
beforeEach(() => {
  vi.resetModules();
  sessionStorage.clear();
  assign.mockClear();
  vi.stubGlobal("location", { assign });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

// WEB-U-608: going to sign-in keeps the open boxes' texts first, and never waits long for that.
it("WEB-U-608 goes at once when no message box is open", async () => {
  (await page())("/login", "me");
  expect(assign).toHaveBeenCalledExactlyOnceWith("/login");
});
it("WEB-U-608 goes after 3 s, once, when what keeps the texts doesn't load", async () => {
  vi.useFakeTimers();
  keeps.load = () => new Promise(() => undefined);
  (await page(box))("/login", "me");
  await vi.advanceTimersByTimeAsync(2999);
  expect(assign).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(assign).toHaveBeenCalledExactlyOnceWith("/login");
});
it("WEB-U-608 goes, without the texts, when what keeps them can't load", async () => {
  keeps.load = () => Promise.reject(new Error("gone"));
  (await page(box))("/login", "me");
  await vi.waitFor(() => expect(assign).toHaveBeenCalledOnce());
  expect(sessionStorage.getItem(UNSENT_KEY)).toBeNull();
});
it("WEB-U-608 keeps the texts before it goes", async () => {
  keeps.load = () => Promise.resolve();
  let then: string | null = null;
  assign.mockImplementationOnce(() => {
    then = sessionStorage.getItem(UNSENT_KEY);
  });
  (await page(box))("/login", "me");
  await vi.waitFor(() => expect(assign).toHaveBeenCalledOnce());
  expect(then).toContain("oak chairs");
});
