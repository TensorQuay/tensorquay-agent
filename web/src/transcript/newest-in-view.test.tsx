import { render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useNewestInView } from "./newest-in-view";

const ROW = 100;
const VIEW = 150;

/** Lays the list out as a browser would: rows of 100 px in a box that shows 150 px. */
function layOut() {
  const rect = (top: number, height: number) =>
    ({ top, bottom: top + height, height }) as DOMRect;
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
    function (this: Element) {
      if (this.tagName === "UL") return rect(0, VIEW);
      const list = this.parentElement!;
      return rect(
        [...list.children].indexOf(this) * ROW - list.scrollTop,
        Number(this.getAttribute("data-height") ?? ROW),
      );
    },
  );
  vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(VIEW);
  vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(
    function (this: Element) {
      return this.children.length * ROW;
    },
  );
}

type Message = { id: string; author: { id: string } };
const by = (author: string, ...ids: string[]): Message[] =>
  ids.map((id) => ({ id, author: { id: author } }));

function List({
  held,
  dropped = [],
  tall = false,
}: {
  held: Message[];
  dropped?: Message[];
  tall?: boolean;
}) {
  const list = useNewestInView(held, "me");
  return held.length + dropped.length > 0 ? (
    <ul ref={list}>
      {[...held, ...dropped].map((message) => (
        <li key={message.id} data-height={tall ? 180 : undefined} />
      ))}
    </ul>
  ) : null;
}

const top = () => document.querySelector("ul")!.scrollTop;
const scrollTo = (value: number) => {
  const list = document.querySelector("ul")!;
  list.scrollTop = value;
  list.dispatchEvent(new Event("scroll"));
};

describe("WEB-U-613 the waiting list goes to the message that joins it", () => {
  afterEach(() => vi.restoreAllMocks());

  it("shows what the person sends, also while they read further up", () => {
    layOut();
    const { rerender } = render(<List held={by("me", "1")} />);
    rerender(<List held={by("me", "1", "2")} />);
    expect(top()).toBe(50);
    rerender(<List held={by("me", "1", "2", "3")} />);
    expect(top()).toBe(150);
    scrollTo(0);
    rerender(<List held={by("me", "1", "2", "3", "4")} />);
    expect(top()).toBe(250);
  });

  it("follows another person's message at the list's end, never from further up", () => {
    layOut();
    const { rerender } = render(<List held={by("me", "1")} />);
    rerender(<List held={by("me", "1", "2")} />);
    rerender(<List held={[...by("me", "1", "2"), ...by("other", "3")]} />);
    expect(top()).toBe(150);
    scrollTo(0);
    rerender(<List held={[...by("me", "1", "2"), ...by("other", "3", "4")]} />);
    expect(top()).toBe(0);
  });

  it("stays at the start when the page opens, and where it is when a message goes", () => {
    layOut();
    const { rerender } = render(<List held={[]} />);
    rerender(<List held={by("me", "1", "2", "3")} />);
    expect(top()).toBe(0);
    rerender(<List held={by("me", "2", "3")} />);
    expect(top()).toBe(0);
  });

  it("shows a message sent before the list of earlier ones was read", () => {
    layOut();
    const { rerender } = render(<List held={by("me", "5")} />);
    rerender(<List held={by("me", "1", "2", "3", "4", "5")} />);
    expect(top()).toBe(350);
  });

  it("finds the waiting message above those that weren't sent", () => {
    layOut();
    const dropped = by("me", "a", "b", "c");
    const { rerender } = render(<List held={[]} dropped={dropped} />);
    rerender(<List held={by("me", "1", "2")} dropped={dropped} />);
    expect(top()).toBe(50);
  });

  it("shows the beginning of a message taller than the list", () => {
    layOut();
    const { rerender } = render(<List held={by("me", "1")} />);
    rerender(<List held={by("me", "1", "2")} tall />);
    expect(top()).toBe(100);
  });
});
