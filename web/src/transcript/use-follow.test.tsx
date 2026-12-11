import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { readerScrolling } from "../ui/OverlayScrollbar";

import { useFollow } from "./use-follow";

function Feed({ sequence }: { sequence: number }) {
  const {
    ref: scrollRef,
    contentRef,
    onScroll,
    resume,
    paused,
    unseen,
  } = useFollow(sequence);
  return (
    <>
      <div
        role="region"
        aria-label="Transcript"
        ref={scrollRef}
        onScroll={onScroll}
      >
        <div ref={contentRef} />
      </div>
      {paused && (
        <button onClick={() => resume("reader")}>
          Jump to latest ({unseen} new)
        </button>
      )}
      <button onClick={() => resume()}>Send</button>
    </>
  );
}
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
function setup() {
  let height = 200;
  let client = 200;
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
    () => client,
  );
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(
    () => height,
  );
  const view = render(<Feed sequence={0} />);
  const region = screen.getByRole("region", { name: "Transcript" });
  const update = (sequence: number, contentHeight = 200 + sequence * 10) => {
    height = contentHeight;
    view.rerender(<Feed sequence={sequence} />);
  };
  return {
    region,
    update,
    resize: (value: number) => {
      height = value;
    },
    /** The view's own height, as a taller window or a closed panel changes it. */
    viewport: (value: number) => {
      client = value;
    },
    unmount: view.unmount,
  };
}

/** The reader moves the view, by a wheel on the transcript as they would: only their own input pauses following. */
function readerScroll(region: HTMLElement, top: number) {
  fireEvent.wheel(region);
  region.scrollTop = top;
  fireEvent.scroll(region);
}

describe("WEB-U-015 transcript follow mode", () => {
  it("follows delayed content size changes, preserves a paused reader and releases observation", () => {
    let changed: (() => void) | undefined;
    const disconnect = vi.fn();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          changed = callback;
        }
        observe() {}
        disconnect = disconnect;
      },
    );
    const { region, resize, unmount } = setup();
    resize(1200);
    act(() => changed?.());
    expect(region.scrollTop).toBe(1000);
    readerScroll(region, 100);
    resize(1400);
    act(() => changed?.());
    expect(region.scrollTop).toBe(100);
    unmount();
    expect(disconnect).toHaveBeenCalledOnce();
  });

  it("resumes when the view grows until nothing is left below, with no scroll event", () => {
    // The demo's evidence (12 Oct 2026): paused after reading up, then the window grew to fit the whole task; the
    // browser clamps the scroll position without a scroll event, and "Jump to latest" stayed with nothing to jump to.
    let changed: (() => void) | undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          changed = callback;
        }
        observe() {}
        disconnect() {}
      },
    );
    const { region, resize, viewport } = setup();
    resize(1200);
    act(() => changed?.());
    readerScroll(region, 100);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
    // Still something below: it stays paused.
    viewport(600);
    act(() => changed?.());
    expect(region.scrollTop).toBe(100);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
    // Everything fits now.
    viewport(1200);
    region.scrollTop = 0;
    act(() => changed?.());
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
    // And it follows again: new content keeps the view at the bottom.
    resize(1500);
    act(() => changed?.());
    expect(region.scrollTop).toBe(300);
  });

  it("follows layout growth without a new event, but leaves a paused reader in place", () => {
    const { region, update } = setup();
    update(100);
    update(100, 1400);
    expect(region.scrollTop).toBe(1200);
    readerScroll(region, 100);
    update(100, 1600);
    expect(region.scrollTop).toBe(100);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
  });

  it("keeps all 200 flushes at the bottom", () => {
    const { region, update } = setup();
    for (let sequence = 1; sequence <= 200; sequence++) {
      update(sequence);
      expect(region.scrollTop).toBe(region.scrollHeight - region.clientHeight);
    }
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });

  it.each(["Jump to latest (7 new)", "Send"])(
    "pauses on scroll-up, counts new updates and resumes with %s",
    (button) => {
      const { region, update } = setup();
      update(100);
      readerScroll(region, 100);
      update(107);
      expect(region.scrollTop).toBe(100);
      expect(
        screen.getByRole("button", { name: "Jump to latest (7 new)" }),
      ).toBeVisible();
      fireEvent.click(screen.getByRole("button", { name: button }));
      expect(region.scrollTop).toBe(region.scrollHeight - region.clientHeight);
      update(108);
      expect(region.scrollTop).toBe(region.scrollHeight - region.clientHeight);
      expect(
        screen.queryByRole("button", { name: /Jump to latest/ }),
      ).toBeNull();
    },
  );

  it("resumes when the reader returns to the bottom threshold", () => {
    const { region, update } = setup();
    update(100);
    readerScroll(region, 0);
    update(105);
    readerScroll(region, region.scrollHeight - region.clientHeight - 1);
    update(106);
    expect(region.scrollTop).toBe(region.scrollHeight - region.clientHeight);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });
});

// WEB-E2E-018 failed once under load: on a flush the latest line was below the view, follow had stopped. The page's own
// scroll to the bottom fires its scroll event a frame later; if the content grows in between (a part loading, the next
// delta), that event finds the view short of the bottom and was taken for the reader scrolling up. Only a reader moving
// up, above where the page last put the view, pauses following.
describe("WEB-U-219 follow survives growth before its own scroll event", () => {
  it("keeps following when the content grows before the page's scroll event arrives", () => {
    const { region, update, resize } = setup();
    update(10);
    expect(region.scrollTop).toBe(100);
    // The content grows; the page's own scroll event arrives after it, the view where the page put it.
    resize(800);
    fireEvent.scroll(region);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
    // And it catches up at once, rather than waiting for the next change.
    expect(region.scrollTop).toBe(600);
    update(11, 900);
    expect(region.scrollTop).toBe(700);
  });

  it("still pauses when the reader scrolls up above where the page put the view", () => {
    const { region, update } = setup();
    update(10);
    readerScroll(region, 40);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
    update(11, 900);
    expect(region.scrollTop).toBe(40);
  });
});

// F (16f's combined e2e, WEB-U-015's "a paused view that grows to fit everything follows again" failed once under
// load): the reader moved the view up, and before its scroll event (a frame later) a commit or a resize put the view
// back at the bottom, so the reader's scroll was lost and the view jumped back. A view the page finds above where it
// put it, with something left below, is the reader's: following pauses there and then.
describe("WEB-U-378 a reader's scroll up survives a change before its scroll event", () => {
  it("keeps the reader's place when a commit lands first", () => {
    const { region, update } = setup();
    update(10);
    expect(region.scrollTop).toBe(100);
    fireEvent.wheel(region);
    region.scrollTop = 0;
    update(11, 900);
    expect(region.scrollTop).toBe(0);
    fireEvent.scroll(region);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
  });

  it("keeps the reader's place when a resize lands first", () => {
    let changed: (() => void) | undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          changed = callback;
        }
        observe() {}
        disconnect() {}
      },
    );
    const { region, update, resize } = setup();
    update(10);
    fireEvent.wheel(region);
    region.scrollTop = 0;
    resize(900);
    act(() => changed?.());
    expect(region.scrollTop).toBe(0);
    // It counts from the latest message, though the observer was set up at the first.
    update(12, 900);
    expect(
      screen.getByRole("button", { name: "Jump to latest (2 new)" }),
    ).toBeVisible();
  });

  it("still follows when the content shrinks under the view", () => {
    const { region, update } = setup();
    update(30);
    expect(region.scrollTop).toBe(300);
    // A shorter transcript clamps the view: nothing is left below, so that isn't the reader.
    region.scrollTop = 100;
    update(31, 300);
    expect(region.scrollTop).toBe(100);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });
});

// WEB-U-485: the transcript's overlay bar shows for the reader's own scrolling only. Jump to latest is theirs, so it
// tells the bar; the page following new output, and a send moving the view to the reply, never do.
describe("WEB-U-485 Jump to latest is the reader's scrolling, following isn't", () => {
  it("tells the bar for Jump to latest only", () => {
    let now = 1_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    const { region, update } = setup();
    update(50);
    expect(region.scrollTop).toBe(500);
    expect(readerScrolling(region)).toBe(false);
    readerScroll(region, 0);
    // A second and more later, so the reader's own wheel is over.
    now += 1001;
    update(60);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(region.scrollTop).toBe(600);
    expect(readerScrolling(region)).toBe(false);
    readerScroll(region, 0);
    now += 1001;
    update(70);
    fireEvent.click(screen.getByRole("button", { name: /Jump to latest/ }));
    expect(region.scrollTop).toBe(700);
    expect(readerScrolling(region)).toBe(true);
  });
});

// WEB-U-567 (the owner's phone, 11 Dec 2026): on an iPhone the transcript showed "Jump to latest · 445 new" while the
// agent worked, though nobody had scrolled. WebKit put the view at the transcript's top during the commit in which a
// sent message replaced its pending copy, and the commit's own check took that for the reader (WEB-U-378). A move a
// commit or a resize finds is the reader's only with their input on the transcript (a wheel, a touch, a key or a
// pointer, within a second); otherwise the view goes back to the bottom. Under load, WebKit also lifted the view 72 px
// as a placeholder gave way to its tool card, and that scroll event came before the resize observer: a scroll event
// with no input that comes with a content change goes back to the bottom too. A scroll event on content the page has
// already followed still pauses without input (the browser's find, a screen reader).
describe("WEB-U-567 a move the browser makes during an update never pauses following", () => {
  it("goes back to the bottom when a commit finds the view moved up by the browser", () => {
    const { region, update } = setup();
    update(10);
    expect(region.scrollTop).toBe(100);
    region.scrollTop = 0;
    update(11, 900);
    expect(region.scrollTop).toBe(700);
    fireEvent.scroll(region);
    expect(region.scrollTop).toBe(700);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });

  it("goes back to the bottom when a resize finds the view moved up by the browser", () => {
    let changed: (() => void) | undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          changed = callback;
        }
        observe() {}
        disconnect() {}
      },
    );
    const { region, update, resize } = setup();
    update(10);
    region.scrollTop = 0;
    resize(900);
    act(() => changed?.());
    expect(region.scrollTop).toBe(700);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });

  it.each([
    "wheel",
    "touchStart",
    "touchMove",
    "keyDown",
    "pointerDown",
  ] as const)(
    "keeps the reader's place for their %s when a commit lands before their scroll event",
    (input) => {
      const { region, update } = setup();
      update(10);
      fireEvent[input](region);
      region.scrollTop = 0;
      update(12, 900);
      expect(region.scrollTop).toBe(0);
      // Paused at that commit: the next one counts as new.
      update(13, 1000);
      expect(region.scrollTop).toBe(0);
      expect(
        screen.getByRole("button", { name: "Jump to latest (1 new)" }),
      ).toBeVisible();
    },
  );

  it("takes a move a commit finds more than a second after the reader's input for the browser's", () => {
    let now = 1_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    const { region, update } = setup();
    update(10);
    fireEvent.touchStart(region);
    now += 1001;
    region.scrollTop = 0;
    update(11, 900);
    expect(region.scrollTop).toBe(700);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });

  it("goes back to the bottom when a scroll event finds the view moved up as the content changed", () => {
    const { region, update, resize } = setup();
    update(10);
    expect(region.scrollTop).toBe(100);
    // A placeholder gives way to its card: the browser lifts the view, then the content is taller than when placed.
    region.scrollTop = 28;
    resize(373);
    fireEvent.scroll(region);
    expect(region.scrollTop).toBe(173);
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
    update(11, 400);
    expect(region.scrollTop).toBe(200);
  });

  it("pauses for the reader's own scroll that comes as the content changes", () => {
    const { region, update, resize } = setup();
    update(10);
    fireEvent.wheel(region);
    region.scrollTop = 28;
    resize(373);
    fireEvent.scroll(region);
    expect(region.scrollTop).toBe(28);
    update(11, 400);
    expect(region.scrollTop).toBe(28);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
  });

  it("still pauses for a scroll event with no input on content already followed (the browser's find, a screen reader)", () => {
    const { region, update } = setup();
    update(10);
    region.scrollTop = 0;
    fireEvent.scroll(region);
    update(11, 900);
    expect(region.scrollTop).toBe(0);
    expect(
      screen.getByRole("button", { name: /Jump to latest/ }),
    ).toBeVisible();
  });
});
