import { act, render } from "@testing-library/react";
import { Suspense, use, type Ref } from "react";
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

// On a short screen the waiting block's heading and list scroll together in one place, around the list (WEB-E2E-177,
// decided on 21 Dec 2026): what joins the list is brought into view there, as the list itself would.
describe("WEB-U-613 on a short screen the place around the list scrolls", () => {
  afterEach(() => vi.restoreAllMocks());

  function Around({ held }: { held: Message[] }) {
    const list = useNewestInView(held, "me");
    return (
      <div data-testid="around" style={{ overflowY: "auto" }}>
        <ul ref={list} style={{ overflowY: "visible" }}>
          {held.map((message) => (
            <li key={message.id} />
          ))}
        </ul>
      </div>
    );
  }

  /** The place shows 150 px; the list is as long as its rows and moves with the place's scroll. */
  function layOutAround() {
    const rect = (top: number, height: number) =>
      ({ top, bottom: top + height, height }) as DOMRect;
    const around = () =>
      document.querySelector<HTMLElement>("[data-testid=around]")!;
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
      function (this: Element) {
        if (this.tagName === "DIV") return rect(0, VIEW);
        if (this.tagName === "UL")
          return rect(-around().scrollTop, this.children.length * ROW);
        const list = this.parentElement!;
        return rect(
          [...list.children].indexOf(this) * ROW - around().scrollTop,
          ROW,
        );
      },
    );
    vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(
      function (this: Element) {
        return this.tagName === "DIV" ? VIEW : this.children.length * ROW;
      },
    );
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(
      function (this: Element) {
        return (this.querySelector("ul") ?? this).children.length * ROW;
      },
    );
    return around;
  }

  it("brings what the person sends into view in the place, not in the list", () => {
    const around = layOutAround();
    const { rerender } = render(<Around held={by("me", "1")} />);
    rerender(<Around held={by("me", "1", "2")} />);
    expect(around().scrollTop).toBe(50);
    expect(document.querySelector("ul")!.scrollTop).toBe(0);
  });

  it("follows another person's message only from the place's end", () => {
    const around = layOutAround();
    const { rerender } = render(<Around held={by("me", "1", "2")} />);
    rerender(<Around held={by("me", "1", "2", "3")} />);
    expect(around().scrollTop).toBe(150);
    around().scrollTop = 0;
    around().dispatchEvent(new Event("scroll"));
    rerender(
      <Around held={[...by("me", "1", "2", "3"), ...by("other", "4")]} />,
    );
    expect(around().scrollTop).toBe(0);
  });
});

// The waiting block's code comes on its own (WEB-U-681), so an opened page may know what waits before it can draw the
// list: seen on a slow runner on 22 Dec 2026, where the next message sent stayed out of sight below.
describe("WEB-U-613 the list is drawn after what waits in it is known", () => {
  afterEach(() => vi.restoreAllMocks());

  /** The block's list, whose code is still on its way until `code` resolves. */
  function Block({
    held,
    list,
    code,
  }: {
    held: Message[];
    list: Ref<HTMLUListElement>;
    code: Promise<void>;
  }) {
    use(code);
    return (
      <ul ref={list}>
        {held.map((message) => (
          <li key={message.id} />
        ))}
      </ul>
    );
  }
  function Page({ held, code }: { held: Message[]; code: Promise<void> }) {
    const list = useNewestInView(held, "me");
    return (
      <Suspense fallback={null}>
        {held.length > 0 && <Block held={held} list={list} code={code} />}
      </Suspense>
    );
  }
  const settled = <T,>(work: () => T) => act(() => Promise.resolve(work()));
  async function opened(held: Message[]) {
    layOut();
    let arrives = () => {};
    const code = new Promise<void>((resolve) => {
      arrives = resolve;
    });
    const page = (now: Message[]) => <Page held={now} code={code} />;
    const { rerender } = await settled(() => render(page([])));
    await settled(() => rerender(page(held)));
    expect(document.querySelector("ul")).toBeNull();
    return {
      show: (now: Message[]) => settled(() => rerender(page(now))),
      arrive: () => settled(arrives),
    };
  }

  it("shows what the person sends next", async () => {
    const { show, arrive } = await opened(by("me", "1", "2", "3"));
    await arrive();
    expect(top()).toBe(0);
    await show(by("me", "1", "2", "3", "4"));
    expect(top()).toBe(250);
  });

  it("shows what the person sent before the list was drawn", async () => {
    const { show, arrive } = await opened(by("me", "1", "2", "3"));
    await show(by("me", "1", "2", "3", "4"));
    await arrive();
    expect(top()).toBe(250);
  });

  it("leaves a person who reads further up where they are", async () => {
    const { show, arrive } = await opened(by("me", "1", "2", "3"));
    await arrive();
    await show(by("me", "1", "2", "3", "4"));
    scrollTo(0);
    await show([...by("me", "1", "2", "3", "4"), ...by("other", "5")]);
    expect(top()).toBe(0);
  });
});
