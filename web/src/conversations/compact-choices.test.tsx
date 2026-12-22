import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ConversationBar } from "./ConversationBar";

// Layout the test sets: the bar's width, and the pickers' and controls' own widths while the names show.
let barWidth = 800;
let pickersWidth = 300;
// The second row's own widths, while the names show: the choices and Screen; null is the one row.
let phone: { choices: number; screen: number } | null = null;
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
