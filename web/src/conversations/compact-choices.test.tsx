import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ConversationBar } from "./ConversationBar";

// Layout the test sets: the bar's width, and the pickers' and controls' own widths while the names show.
let barWidth = 800;
let pickersWidth = 300;
// The second row's own widths, while the names show: the choices and Screen; null is the one row.
let phone: { choices: number; screen: number } | null = null;
let thinkingWidth = 120;
const observers: (() => void)[] = [];

beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(
    function (this: HTMLElement) {
      return this.classList.contains("conversation-bar-main") ? barWidth : 0;
    },
  );
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(
    function (this: HTMLElement) {
      if (this.classList.contains("header-choices")) return phone?.choices ?? 0;
      if (this.classList.contains("screen-toggle")) return phone?.screen ?? 0;
      // The Thinking choice's button, with its name showing.
      if (
        this.classList.contains("picker-button") &&
        this.closest("[data-yield]")
      )
        return thinkingWidth;
      // No box of its own where it steps aside for the second row.
      return this.classList.contains("conversation-pickers") && !phone
        ? pickersWidth
        : 0;
    },
  );
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly callback: () => void) {
        observers.push(() => this.callback());
      }
      observe() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  observers.length = 0;
  barWidth = 800;
  pickersWidth = 300;
  phone = null;
  thinkingWidth = 120;
});

function show(name = "Local model") {
  return render(
    <ConversationBar
      title="Quarterly numbers"
      choices={
        <span className="header-choices">
          <span className="picker-name">{name}</span>
        </span>
      }
    />,
  );
}
const bar = () => screen.getByRole("region", { name: "Task header" });
const resize = (width: number) =>
  act(() => {
    barWidth = width;
    for (const notify of observers) notify();
  });

// Beside the Files panel at 1280 the header fell back to icons although the names fitted. The
// icons are for when the names don't fit beside the title's and status's least room (8rem and 4rem).
describe("WEB-U-125 the header's pickers show their names whenever they fit", () => {
  it("shows the names when they fit, and the icons when they don't", () => {
    // Needed: the pickers and controls (300) + the title's least (128) + the status's least (64) = 492.
    show();
    expect(bar()).not.toHaveAttribute("data-compact");
    resize(491);
    expect(bar()).toHaveAttribute("data-compact");
    resize(492);
    expect(bar()).not.toHaveAttribute("data-compact");
  });

  it("measures again when a name changes", async () => {
    const { rerender } = show();
    resize(520);
    expect(bar()).not.toHaveAttribute("data-compact");
    // A longer model name: the pickers need 360 now, 552 in all.
    pickersWidth = 360;
    rerender(
      <ConversationBar
        title="Quarterly numbers"
        choices={
          <span className="header-choices">
            <span className="picker-name">A much longer model name</span>
          </span>
        }
      />,
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(bar()).toHaveAttribute("data-compact");
  });

  it("never goes compact without pickers", () => {
    render(<ConversationBar title="Quarterly numbers" />);
    resize(100);
    expect(bar()).not.toHaveAttribute("data-compact");
  });
});

describe("WEB-U-638 the second row's names give way to icons, never cut", () => {
  const row = (width: number, second: { choices: number; screen: number }) => {
    barWidth = width;
    phone = second;
    return render(
      <>
        <style>{".conversation-pickers { display: contents }"}</style>
        <ConversationBar
          title="Quarterly numbers"
          choices={<span className="header-choices task-choices" />}
          panel={<span className="screen-toggle" />}
        />
      </>,
    );
  };

  it("shows the names where they fit beside Screen, and the icons where they don't", () => {
    row(288, { choices: 252, screen: 36 });
    expect(bar()).not.toHaveAttribute("data-compact");
    resize(287);
    expect(bar()).toHaveAttribute("data-compact");
    resize(288);
    expect(bar()).not.toHaveAttribute("data-compact");
  });

  // WEB-U-901: which environments have a desktop is read by itself, so Screen can come after the names were measured. It
  // then stood in a third row (found by WEB-E2E-192 on 29 Dec 2026).
  it("measures again when Screen comes after the names, and when it goes (WEB-U-901)", async () => {
    barWidth = 287;
    phone = { choices: 252, screen: 36 };
    const task = (desktop: boolean) => (
      <>
        <style>{".conversation-pickers { display: contents }"}</style>
        <ConversationBar
          title="Quarterly numbers"
          choices={<span className="header-choices task-choices" />}
          panel={desktop ? <span className="screen-toggle" /> : null}
        />
      </>
    );
    const { rerender } = render(task(false));
    expect(bar()).not.toHaveAttribute("data-compact");
    const settle = () =>
      act(async () => {
        await Promise.resolve();
      });
    rerender(task(true));
    await settle();
    expect(bar()).toHaveAttribute("data-compact");
    rerender(task(false));
    await settle();
    expect(bar()).not.toHaveAttribute("data-compact");
  });

  it("gives Screen's room to the names in a task without a desktop", () => {
    row(288, { choices: 288, screen: 0 });
    expect(bar()).not.toHaveAttribute("data-compact");
  });

  it("measures the second row anew when the one row becomes two, and back", () => {
    const { container } = row(400, { choices: 200, screen: 36 });
    const style = container.querySelector("style")!;
    style.textContent = "";
    const two = phone;
    phone = null;
    // One row: 300 + 128 + 64 = 492 are needed, and 480 are there.
    resize(480);
    expect(bar()).toHaveAttribute("data-compact");
    style.textContent = ".conversation-pickers { display: contents }";
    phone = two;
    resize(400);
    expect(bar()).not.toHaveAttribute("data-compact");
  });
});

// ADR-0047's third choice in the header: Thinking gives way first, as its icon (36 px, the Files button's size), while
// the model and the environment keep their names; all three are icons only when that isn't enough either.
const THREE = (
  <span className="header-choices">
    <span className="choice-row">
      <button className="picker-button">Model</button>
    </span>
    <span className="choice-row" data-yield="">
      <button className="picker-button">Thinking</button>
    </span>
    <span className="choice-row">
      <button className="picker-button">Environment</button>
    </span>
  </span>
);

describe("WEB-U-705 Thinking is the first of the header's choices to become its icon", () => {
  function showThree(title = "Quarterly numbers") {
    return render(<ConversationBar title={title} choices={THREE} />);
  }

  it("turns Thinking into its icon first, then all three", () => {
    // Every name: 300 + 128 + 64 = 492. Thinking as its icon: 492 - 120 + 36 = 408.
    showThree();
    expect(bar()).not.toHaveAttribute("data-compact");
    resize(491);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    resize(408);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    resize(407);
    expect(bar()).toHaveAttribute("data-compact", "all");
    resize(492);
    expect(bar()).not.toHaveAttribute("data-compact");
  });

  // Found by WEB-E2E-135 on 21 Dec 2026: at 1280 a long title was cut while Thinking kept its name. Thinking keeps its
  // name only beside the whole title; the model and the environment, beside its least room, as before.
  it("turns Thinking into its icon before the title is cut", () => {
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(
      function (this: HTMLElement) {
        return this.tagName === "H1" ? 300 : 0;
      },
    );
    // Every name beside the whole title: 492 + (300 - 128) = 664.
    showThree();
    expect(bar()).not.toHaveAttribute("data-compact");
    resize(663);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    resize(664);
    expect(bar()).not.toHaveAttribute("data-compact");
  });

  // Found in review on 21 Dec 2026: a task's automatic title arrives after its first run, and the header didn't measure
  // again, so at 1280 beside Files the long title was cut while Thinking kept its name.
  it("measures again when the title changes", async () => {
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(
      function (this: HTMLElement) {
        return this.tagName === "H1" ? (this.textContent?.length ?? 0) * 10 : 0;
      },
    );
    // A 7-letter title (70 px) needs no more than its least room: every name fits at 600 (492 needed).
    const { rerender } = showThree("Untitled");
    resize(600);
    expect(bar()).not.toHaveAttribute("data-compact");
    // A 30-letter title (300 px): every name beside it needs 664.
    rerender(
      <ConversationBar
        title="Quarterly numbers by its region"
        choices={THREE}
      />,
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(bar()).toHaveAttribute("data-compact", "thinking");
  });

  // Found by WEB-E2E-192 on 22 Dec 2026: at 768 px a running task's state in Tamil was cut (106 of its 148 px) while
  // Thinking kept its name. Thinking keeps its name only beside the whole state too.
  const showState = (words: string) =>
    render(
      <ConversationBar
        title="Quarterly numbers"
        status={
          <div className="conversation-status">
            <span role="group">{words}</span>
          </div>
        }
        choices={THREE}
      />,
    );
  const stateWidth = () =>
    vi
      .spyOn(HTMLElement.prototype, "scrollWidth", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.getAttribute("role") === "group"
          ? (this.textContent?.length ?? 0) * 10
          : 0;
      });

  it("turns Thinking into its icon before the state is cut", () => {
    stateWidth();
    // A 20-letter state (200 px) beside every name: 492 + (200 - 64) = 628.
    showState("Working, 12 seconds.");
    resize(628);
    expect(bar()).not.toHaveAttribute("data-compact");
    resize(627);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    // Found by WEB-E2E-192 on 22 Dec 2026: a waiting state in Tamil was cut at 768 px with Thinking as its icon. The
    // model and the environment give way too before the state is cut: 408 + 136 = 544.
    resize(544);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    resize(543);
    expect(bar()).toHaveAttribute("data-compact", "all");
  });

  it("measures again when the state's words change", async () => {
    stateWidth();
    // "Ready" (50 px) needs no more than its least room: every name fits at 600 (492 needed).
    const { rerender } = showState("Ready");
    resize(600);
    expect(bar()).not.toHaveAttribute("data-compact");
    // A run starts: its 20-letter state needs 628 beside every name.
    rerender(
      <ConversationBar
        title="Quarterly numbers"
        status={
          <div className="conversation-status">
            <span role="group">Working, 12 seconds.</span>
          </div>
        }
        choices={THREE}
      />,
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(bar()).toHaveAttribute("data-compact", "thinking");
  });

  // Found by WEB-E2E-192 on 22 Dec 2026: on a phone, the second row showed every name past the screen's edge until React
  // rendered the change later. The header changes before the browser paints the new width.
  it("changes within the resize, before the next paint", () => {
    showThree();
    resize(600);
    barWidth = 407;
    for (const notify of observers) notify();
    expect(bar()).toHaveAttribute("data-compact", "all");
  });

  it("goes straight to all icons without a Thinking choice", () => {
    show();
    resize(491);
    expect(bar()).toHaveAttribute("data-compact", "all");
  });
});

// On a phone the choices share the second row with Screen (WEB-E2E-192): Thinking gives way there first too, before the
// model's name, so the row never wraps into a third (held-phone:241 found the picker adding a row, 21 Dec 2026).
describe("WEB-U-708 on a phone's second row Thinking gives way first", () => {
  it("turns Thinking into its icon first, then all, and never needs a third row", () => {
    // The second row: the choices (252, Thinking 120 of it) and Screen (36) need 288; Thinking as its icon 204.
    barWidth = 288;
    phone = { choices: 252, screen: 36 };
    render(
      <>
        <style>{".conversation-pickers { display: contents }"}</style>
        <ConversationBar
          title="Quarterly numbers"
          choices={
            <span className="header-choices task-choices">
              <span className="choice-row">
                <button className="picker-button">Model</button>
              </span>
              <span className="choice-row" data-yield="">
                <button className="picker-button">Thinking</button>
              </span>
              <span className="choice-row">
                <button className="picker-button">Environment</button>
              </span>
            </span>
          }
          panel={<span className="screen-toggle" />}
        />
      </>,
    );
    expect(bar()).not.toHaveAttribute("data-compact");
    resize(287);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    resize(204);
    expect(bar()).toHaveAttribute("data-compact", "thinking");
    resize(203);
    expect(bar()).toHaveAttribute("data-compact", "all");
    resize(288);
    expect(bar()).not.toHaveAttribute("data-compact");
  });
});

// The observers that measure the header go with it (a task switch remounts it, keyed by the task), and only one set
// watches at a time, however often the compaction changes (the state's words change once a second during a run).
describe("WEB-U-705 the header's observers are given back", () => {
  it("keeps one set while it lives and disconnects them on a task switch and when it goes", () => {
    const live = { resize: 0, mutation: 0 };
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly callback: () => void) {
          observers.push(() => this.callback());
        }
        observe() {
          live.resize += 1;
        }
        disconnect() {
          live.resize -= 1;
        }
      },
    );
    const Real = globalThis.MutationObserver;
    vi.stubGlobal(
      "MutationObserver",
      class extends Real {
        watched = false;
        override observe(target: Node, options?: MutationObserverInit) {
          if (!this.watched) live.mutation += 1;
          this.watched = true;
          super.observe(target, options);
        }
        override disconnect() {
          if (this.watched) live.mutation -= 1;
          this.watched = false;
          super.disconnect();
        }
      },
    );
    const task = (id: string) => (
      <ConversationBar
        key={id}
        title={`Task ${id}`}
        status={
          <div className="conversation-status">
            <span role="group">Ready</span>
          </div>
        }
        choices={THREE}
      />
    );
    const { rerender, unmount } = render(task("a"));
    // The bar's size, and the choices' and the state's words.
    expect(live).toEqual({ resize: 1, mutation: 2 });
    resize(491);
    resize(407);
    resize(800);
    expect(live).toEqual({ resize: 1, mutation: 2 });
    rerender(task("b"));
    expect(live).toEqual({ resize: 1, mutation: 2 });
    unmount();
    expect(live).toEqual({ resize: 0, mutation: 0 });
  });
});
