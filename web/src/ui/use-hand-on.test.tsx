import { fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { describe, expect, it, vi } from "vitest";

import { useHandOn } from "./use-hand-on";

// TEST: WEB-U-601
describe("WEB-U-601 Enter held down on a control that goes presses nothing after it", () => {
  function Row({ onGo }: { onGo: () => void }) {
    const own = useRef<HTMLButtonElement>(null);
    useHandOn(own, {
      list: "ul",
      fallback: () => screen.getByRole("textbox"),
    });
    return (
      <li>
        <button ref={own} type="button" onClick={onGo}>
          Remove
        </button>
      </li>
    );
  }
  function List({ onKey }: { onKey: (repeat: boolean) => void }) {
    const [there, setThere] = useState(true);
    return (
      <>
        <ul>{there && <Row onGo={() => setThere(false)} />}</ul>
        <textarea onKeyDown={(event) => onKey(event.repeat)} />
      </>
    );
  }
  const enter = (node: HTMLElement, repeat = false) =>
    fireEvent.keyDown(node, { key: "Enter", repeat });

  it("until the key is let go: the box that takes the focus doesn't send", () => {
    const onKey = vi.fn();
    render(<List onKey={onKey} />);
    const remove = screen.getByRole("button", { name: "Remove" });
    remove.focus();
    expect(enter(remove)).toBe(true);
    fireEvent.click(remove);
    const box = screen.getByRole("textbox");
    expect(box).toHaveFocus();
    expect(enter(box, true)).toBe(false);
    expect(onKey).not.toHaveBeenCalled();
    fireEvent.keyUp(box, { key: "Enter" });
    expect(enter(box)).toBe(true);
    expect(enter(box, true)).toBe(true);
    expect(onKey.mock.calls).toEqual([[false], [true]]);
  });

  it("nor the control itself, if Enter was already held when it took the focus", () => {
    render(<List onKey={vi.fn()} />);
    expect(enter(screen.getByRole("button", { name: "Remove" }), true)).toBe(
      false,
    );
  });

  it("nor past a new press, if the key was let go in another window", () => {
    const onKey = vi.fn();
    render(<List onKey={onKey} />);
    const remove = screen.getByRole("button", { name: "Remove" });
    remove.focus();
    enter(remove);
    fireEvent.click(remove);
    const box = screen.getByRole("textbox");
    enter(box);
    expect(enter(box, true)).toBe(true);
    expect(onKey).toHaveBeenCalledTimes(2);
  });
});
