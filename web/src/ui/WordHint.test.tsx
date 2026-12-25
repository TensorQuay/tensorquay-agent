import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { WordHint } from "./WordHint";

// WEB-U-777 (decided on 25 Dec 2026): short words whose whole sentence is a hint, for people without a mouse too. Where
// it is placed, and the real keyboard and touch, are measured in the browser (settings-sandboxes.spec.ts).
describe("WEB-U-777 words that carry a hint", () => {
  const sentence = "Runs until its watcher is stopped";
  const show = () => {
    render(<WordHint words="Runs while it watches" hint={sentence} />);
    return screen.getByRole("button", { name: "Runs while it watches" });
  };
  const tip = () => document.querySelector(".action-tooltip");

  it("is read out as the words' description, open or not, and never twice", () => {
    const words = show();
    expect(words).toHaveAccessibleDescription(sentence);
    expect(words).not.toHaveAttribute("title");
    fireEvent.click(words);
    expect(words).toHaveAccessibleDescription(sentence);
    expect(tip()).toHaveAttribute("aria-hidden", "true");
  });

  it("opens on hover and goes as the pointer leaves", () => {
    const holder = show().parentElement as HTMLElement;
    expect(tip()).toBeNull();
    fireEvent.pointerEnter(holder);
    expect(tip()).toHaveTextContent(sentence);
    fireEvent.pointerLeave(holder);
    expect(tip()).toBeNull();
  });

  it("opens on a press, and goes on the next, on one elsewhere, and on Esc", () => {
    const words = show();
    fireEvent.click(words);
    expect(tip()).toHaveTextContent(sentence);
    fireEvent.click(words);
    expect(tip()).toBeNull();
    fireEvent.click(words);
    fireEvent.pointerDown(document.body);
    expect(tip()).toBeNull();
    fireEvent.click(words);
    fireEvent.keyDown(words, { key: "Escape" });
    expect(tip()).toBeNull();
  });
});
