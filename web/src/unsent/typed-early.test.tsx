import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { hydrateRoot, type Root } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { Composer } from "../transcript/Composer";

import { unsent, UNSENT_KEY } from "./boxes";
import { forgetUnsent, returned } from "./store";
import { useUnsent } from "./use-unsent";

const ANA = "0195d8c0-0000-7000-8000-000000000001";
const KEPT = "Order 12 oak chairs.\nDeliver before Friday.";
const EARLY = "Wri";
const LOST = "Your files weren't kept. Attach them again.";

/** New task's message box, as the page builds it: the composer, its text kept by useUnsent. */
function Page() {
  const [text, setText] = useState("");
  const [mode, setMode] = useState("text");
  const lost = useUnsent({
    name: "new",
    account: ANA,
    text,
    setText,
    sending: null,
    files: false,
    mode,
    setMode,
  });
  return (
    <>
      <output aria-label="Mode">{mode}</output>
      <Composer
        run={{ id: null, status: "idle" }}
        sandbox="ready"
        sending={false}
        cancelling={false}
        onSend={() => Promise.resolve(true)}
        onStop={() => Promise.resolve()}
        value={text}
        onChange={setText}
        filesLost={lost}
        initial
      />
    </>
  );
}
const box = () => screen.getByRole<HTMLTextAreaElement>("textbox");
const stored = () => sessionStorage.getItem(UNSENT_KEY);
const keep = (more: object = {}) =>
  sessionStorage.setItem(
    UNSENT_KEY,
    JSON.stringify({
      new: {
        account: ANA,
        text: KEPT,
        files: false,
        mode: "text",
        at: Date.now(),
        ...more,
      },
    }),
  );
const settled = async () => {
  await import("./restore");
  await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
};

let place: HTMLDivElement;
let root: Root | undefined;
/** The server's HTML, `typed` in its box before the scripts ran, then the live page. */
function live(typed: string) {
  place.innerHTML = renderToString(<Page />);
  box().value = typed;
  act(() => {
    root = hydrateRoot(place, <Page />);
  });
}
beforeEach(() => {
  sessionStorage.clear();
  returned.clear();
  unsent.returned = false;
  place = document.createElement("div");
  document.body.append(place);
  fireEvent(document, new Event("visibilitychange"));
});
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  place.remove();
  vi.restoreAllMocks();
});

// WEB-U-731 (18.6.1; found in review on 23 Dec 2026): the box looks empty until the page is live, so a person who types
// then doesn't know that a kept message is about to come back. Neither may push the other out.
describe("WEB-U-731 a kept message and text typed before the page is live", () => {
  it("both stay: the kept one first, a blank line, then what was typed", async () => {
    keep({ mode: "todo", files: true });
    live(EARLY);
    await waitFor(() => expect(box()).toHaveValue(`${KEPT}\n\n${EARLY}`));
    expect(screen.getByLabelText("Mode")).toHaveTextContent("todo");
    expect(screen.getByText(LOST)).toBeVisible();
    // The box holds both now, so the storage lets go; the next page finds them again.
    expect(stored()).toBeNull();
    fireEvent(window, new Event("pagehide"));
    const [one] = Object.values(
      JSON.parse(stored() ?? "{}") as Record<string, { text: string }>,
    );
    expect(one?.text).toBe(`${KEPT}\n\n${EARLY}`);
  });

  it("the caret keeps its place in what the person types", async () => {
    keep();
    live(EARLY);
    box().focus();
    box().setSelectionRange(1, 1);
    await waitFor(() => expect(box()).toHaveValue(`${KEPT}\n\n${EARLY}`));
    expect(box().selectionStart).toBe(KEPT.length + 3);
    expect(box().selectionEnd).toBe(KEPT.length + 3);
  });

  it("what is typed on, before the kept message is back, stays with it", async () => {
    keep();
    live(EARLY);
    fireEvent.change(box(), { target: { value: `${EARLY}te a letter` } });
    await waitFor(() =>
      expect(box()).toHaveValue(`${KEPT}\n\n${EARLY}te a letter`),
    );
  });

  it("the same text, put back by the browser itself, is there once", async () => {
    keep({ files: true });
    live(KEPT);
    await settled();
    expect(box()).toHaveValue(KEPT);
    expect(screen.getByText(LOST)).toBeVisible();
    expect(stored()).toBeNull();
  });

  it("the same text with more behind it is there once, and nothing of it goes", async () => {
    keep();
    live(`${KEPT} Thanks.`);
    await settled();
    expect(box()).toHaveValue(`${KEPT} Thanks.`);
    expect(stored()).toBeNull();
  });

  it("text typed once the page is live: theirs stays, as before", async () => {
    keep();
    live("");
    fireEvent.change(box(), { target: { value: "Cancel the chairs" } });
    await settled();
    expect(box()).toHaveValue("Cancel the chairs");
    expect(stored()).toBeNull();
  });

  it("early text emptied again, and another begun: theirs stays", async () => {
    keep();
    live(EARLY);
    fireEvent.change(box(), { target: { value: "" } });
    fireEvent.change(box(), { target: { value: "Cancel the chairs" } });
    await settled();
    expect(box()).toHaveValue("Cancel the chairs");
  });

  it("an input method at work is waited for, and the kept message isn't lost if the page goes meanwhile", async () => {
    keep();
    live("にほ");
    fireEvent.compositionStart(box());
    await settled();
    expect(box()).toHaveValue("にほ");
    fireEvent(window, new Event("pagehide"));
    expect(stored()).toContain("oak chairs");
    fireEvent.compositionEnd(box());
    await waitFor(() => expect(box()).toHaveValue(`${KEPT}\n\nにほ`));
  });

  it("signed out while an input method is waited for: the kept message doesn't come back", async () => {
    keep();
    live("にほ");
    fireEvent.compositionStart(box());
    await settled();
    forgetUnsent();
    fireEvent.compositionEnd(box());
    await act(() => new Promise((resolve) => setTimeout(resolve, 150)));
    expect(box()).toHaveValue("にほ");
    expect(stored()).toBeNull();
    // What the person writes on is kept as ever.
    fireEvent.change(box(), { target: { value: "にほんの椅子" } });
    fireEvent(window, new Event("pagehide"));
    expect(stored()).toContain("にほんの椅子");
  });

  it("on a page reached with Back, text the browser put in goes, and the person's own kept message is back", async () => {
    vi.spyOn(performance, "getEntriesByType").mockReturnValue([
      { type: "back_forward" } as unknown as PerformanceEntry,
    ]);
    live("Somebody else's words");
    await settled();
    expect(box()).toHaveValue("");
    act(() => root?.unmount());
    keep();
    live("Somebody else's words");
    await waitFor(() => expect(box()).toHaveValue(KEPT));
  });

  // Back in the browser fills a form as it was left, also for the next person who signed in on this computer.
  it("the browser is told not to put a text back itself", () => {
    expect(renderToString(<Page />)).toMatch(
      /<textarea[^>]*autocomplete="off"/i,
    );
  });
});
