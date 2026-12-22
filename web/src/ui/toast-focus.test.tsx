import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Toast } from "./Toast";
import { createToastStore } from "./toast-store";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

// TEST: WEB-U-600
describe("WEB-U-600 a message's Dismiss hands the focus on", () => {
  const dismiss = (message: string) =>
    screen.getByRole("button", { name: `Dismiss ${message}` });
  function show(...messages: string[]) {
    const store = createToastStore(
      messages.map((message) => ({ message, tone: "error" as const })),
    );
    const onBox = vi.fn();
    const page = (before = true) => (
      <>
        {before && <button type="button">Before</button>}
        <input aria-label="Box" onFocus={onBox} />
        <Toast store={store} />
      </>
    );
    const { rerender } = render(page());
    return { store, onBox, takeBefore: () => rerender(page(false)) };
  }
  const before = () => screen.getByRole("button", { name: "Before" });
  function press(message: string) {
    dismiss(message).focus();
    fireEvent.click(dismiss(message));
  }

  it("to the next message's Dismiss, then to the control focused before the messages", () => {
    show("One", "Two");
    before().focus();
    press("One");
    expect(dismiss("Two")).toHaveFocus();
    fireEvent.click(dismiss("Two"));
    expect(before()).toHaveFocus();
  });

  it("past the messages' own buttons: the last one's goes back to the control before them", () => {
    show("One", "Two");
    before().focus();
    dismiss("One").focus();
    press("Two");
    expect(before()).toHaveFocus();
  });

  it("not when the message goes by itself, or the next Enter would press that control", () => {
    vi.useFakeTimers();
    const { store } = show();
    act(() => {
      store.push({ message: "Saved", tone: "success" });
    });
    before().focus();
    dismiss("Saved").focus();
    act(() => {
      vi.advanceTimersByTime(5000);
    });
    expect(document.body).toHaveFocus();
  });

  it("telling the control before so, as a box keeps its focus only if it knows it has it", () => {
    const { onBox } = show("One");
    const box = screen.getByRole("textbox", { name: "Box" });
    box.focus();
    dismiss("One").focus();
    onBox.mockClear();
    fireEvent.click(dismiss("One"));
    expect(box).toHaveFocus();
    expect(onBox).toHaveBeenCalledOnce();
  });

  it("not to a control from an earlier visit", () => {
    // The page has the focus throughout; jsdom says it doesn't while the focus moves.
    const here = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const { store } = show("One", "Two");
    before().focus();
    dismiss("One").focus();
    // Away from the messages to nothing in particular, then back.
    dismiss("One").blur();
    press("Two");
    expect(document.body).toHaveFocus();
    before().focus();
    press("One");
    expect(before()).toHaveFocus();
    before().blur();
    act(() => {
      store.push({ message: "Three", tone: "error" });
    });
    press("Three");
    expect(document.body).toHaveFocus();
    here.mockRestore();
  });

  it("past a move between the messages' buttons, which is the same visit", () => {
    const here = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    show("One", "Two");
    before().focus();
    dismiss("One").focus();
    press("Two");
    expect(before()).toHaveFocus();
    here.mockRestore();
  });

  it("also after a look at another window", () => {
    show("One");
    before().focus();
    dismiss("One").focus();
    const here = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    fireEvent.blur(dismiss("One"));
    here.mockRestore();
    fireEvent.click(dismiss("One"));
    expect(before()).toHaveFocus();
  });

  it("to nothing when the control before is gone, or there was none", () => {
    const { takeBefore } = show("One", "Two");
    press("Two");
    expect(document.body).toHaveFocus();
    before().focus();
    dismiss("One").focus();
    takeBefore();
    fireEvent.click(dismiss("One"));
    expect(document.body).toHaveFocus();
  });

  it("leaves a focus that is elsewhere", () => {
    show("One", "Two");
    before().focus();
    dismiss("One").focus();
    const box = screen.getByRole("textbox", { name: "Box" });
    box.focus();
    fireEvent.click(dismiss("One"));
    expect(box).toHaveFocus();
  });

  it("to a text box before", () => {
    show("One");
    const box = screen.getByRole("textbox", { name: "Box" });
    box.focus();
    press("One");
    expect(box).toHaveFocus();
  });

  it("on a touch screen to a button before, but never a text box, whose keyboard would open", () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === "(pointer: coarse)",
      media: query,
      addEventListener() {},
      removeEventListener() {},
    }));
    show("One", "Two");
    before().focus();
    press("Two");
    expect(before()).toHaveFocus();
    screen.getByRole("textbox", { name: "Box" }).focus();
    press("One");
    expect(document.body).toHaveFocus();
  });

  it("and Enter held down doesn't press that control", () => {
    show("One");
    before().focus();
    dismiss("One").focus();
    fireEvent.keyDown(dismiss("One"), { key: "Enter" });
    fireEvent.click(dismiss("One"));
    expect(before()).toHaveFocus();
    expect(fireEvent.keyDown(before(), { key: "Enter", repeat: true })).toBe(
      false,
    );
  });
});
