import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { catalogue, translator } from "../i18n/translate";

import { levelName, levelWord, ThinkingPicker } from "./ThinkingPicker";

const reasoning = {
  allowed: ["low", "medium", "high", "xhigh"],
  default: "medium",
};

describe("WEB-U-700 the Thinking choice lists the model's levels", () => {
  it("lists the allowed levels in the administrator's order and marks the default", () => {
    render(
      <ThinkingPicker reasoning={reasoning} level={null} onChange={vi.fn()} />,
    );
    // Nothing chosen: the route's default is the level in force.
    const trigger = screen.getByRole("button", { name: "Thinking: Medium" });
    fireEvent.click(trigger);
    const menu = screen.getByRole("menu", { name: "Thinking" });
    const items = within(menu).getAllByRole("menuitemradio");
    expect(items.map((item) => item.textContent)).toEqual([
      "Low",
      "Medium (default)",
      "High",
      "Extra high xhigh",
    ]);
    expect(items[1]).toHaveAttribute("aria-checked", "true");
  });

  it("shows the task's level when the model allows it, else the default", () => {
    const { rerender } = render(
      <ThinkingPicker reasoning={reasoning} level="high" onChange={vi.fn()} />,
    );
    expect(
      screen.getByRole("button", { name: "Thinking: High" }),
    ).toBeVisible();
    // A stored level the route no longer allows is not in force (ADR-0047): the default shows.
    rerender(
      <ThinkingPicker reasoning={reasoning} level="max" onChange={vi.fn()} />,
    );
    expect(
      screen.getByRole("button", { name: "Thinking: Medium" }),
    ).toBeVisible();
  });

  // Found in review on 21 Dec 2026: beside "GPT" and "Workstation", a lone "Medium" said nothing of what it was. Its
  // icon goes before the level wherever the level shows by name, not only where the icon stands for it (WEB-U-106).
  it("shows its icon before the level, also by name", () => {
    render(
      <ThinkingPicker reasoning={reasoning} level={null} onChange={vi.fn()} />,
    );
    const button = screen.getByRole("button", { name: "Thinking: Medium" });
    expect(button).toHaveAttribute("data-icon-named");
    const label = button.querySelector(".button-label");
    expect(
      [...(label?.children ?? [])].map((part) => part.getAttribute("class")),
    ).toEqual(expect.arrayContaining([expect.stringContaining("picker-icon")]));
    expect(label?.querySelector(".picker-icon + .picker-name")).not.toBeNull();
  });

  it("isn't shown for a model without levels, nor while the models load", () => {
    const { container, rerender } = render(
      <ThinkingPicker reasoning={null} level={null} onChange={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
    rerender(
      <ThinkingPicker reasoning={undefined} level={null} onChange={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
  });
});

describe("WEB-U-701 choosing a level", () => {
  it("answers the level chosen, and null for the default", () => {
    const onChange = vi.fn();
    render(
      <ThinkingPicker reasoning={reasoning} level="high" onChange={onChange} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Thinking: High" }));
    fireEvent.click(
      screen.getByRole("menuitemradio", { name: "Extra high xhigh" }),
    );
    expect(onChange).toHaveBeenLastCalledWith("xhigh");
    fireEvent.click(screen.getByRole("button", { name: "Thinking: High" }));
    // Back to the default: the task follows the route's default from then on, even if the administrator changes it.
    fireEvent.click(
      screen.getByRole("menuitemradio", { name: "Medium (default)" }),
    );
    expect(onChange).toHaveBeenLastCalledWith(null);
  });

  // TEST: WEB-U-791
  it("shows the administrator's own word only beside a name that is another word", () => {
    render(
      <ThinkingPicker
        reasoning={{ allowed: ["low", "max", "turbo-2"], default: "low" }}
        level="max"
        onChange={vi.fn()}
      />,
    );
    // The closed button stays short.
    fireEvent.click(screen.getByRole("button", { name: "Thinking: Maximum" }));
    expect(
      screen.getAllByRole("menuitemradio").map((row) => row.textContent),
    ).toEqual(["Low (default)", "Maximum max", "turbo-2"]);
  });

  it("is muted with its reason", () => {
    render(
      <ThinkingPicker
        reasoning={reasoning}
        level={null}
        onChange={vi.fn()}
        disabled
        disabledReason="Stop the current run before changing how much the agent thinks."
      />,
    );
    const trigger = screen.getByRole("button", { name: /^Thinking: Medium/ });
    expect(trigger).toHaveAccessibleDescription(
      "Stop the current run before changing how much the agent thinks.",
    );
    fireEvent.click(trigger);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

const LOCALES = join("src", "i18n", "locales");
const KNOWN = ["minimal", "low", "medium", "high", "xhigh", "max"];
const KEYS = [
  "picker.thinking",
  "picker.thinkingDefault",
  "thinking.level",
  "controls.thinkingBlocked",
  "controls.thinkingRunActive",
  "controls.thinkingNotAllowed",
  "controls.profileSetsThinking",
  "controls.thinkingReset",
];

describe("WEB-U-704 every language has the Thinking texts", () => {
  const codes = readdirSync(LOCALES)
    .filter((name) => name.endsWith(".json"))
    .map((name) => name.slice(0, -".json".length));

  it.each(codes)("%s has every key, and the usual levels as words", (code) => {
    const file = JSON.parse(
      readFileSync(join(LOCALES, `${code}.json`), "utf8"),
    ) as { messages: Record<string, string> };
    for (const key of KEYS) expect(file.messages[key], key).toBeTruthy();
    const t = translator(code, catalogue(file));
    const words = KNOWN.map((level) => levelName(level, t));
    // Each usual level is a word of its own, never the raw value.
    for (const [index, level] of KNOWN.entries())
      expect(words[index], `${code} ${level}`).not.toBe(level);
    expect(new Set(words).size).toBe(KNOWN.length);
    // Any other level is shown as the administrator wrote it.
    expect(levelName("turbo-2", t)).toBe("turbo-2");
    expect(levelWord("turbo-2", t)).toBeNull();
    // Its own word stands beside the name, except where they differ by capitals alone (WEB-U-791).
    for (const [index, level] of KNOWN.entries())
      expect(levelWord(level, t), `${code} ${level}`).toBe(
        words[index]?.toLowerCase() === level ? null : level,
      );
  });

  it("says a level's own word in English for two of them, in Spanish for all (WEB-U-791)", () => {
    const said = (code: string) => {
      const t = translator(
        code,
        catalogue(
          JSON.parse(readFileSync(join(LOCALES, `${code}.json`), "utf8")) as {
            messages: Record<string, string>;
          },
        ),
      );
      return KNOWN.map((level) => levelWord(level, t));
    };
    expect(said("en")).toEqual([null, null, null, null, "xhigh", "max"]);
    expect(said("es")).toEqual(KNOWN);
  });

  it("reads the usual levels in English", () => {
    const t = translator(
      "en",
      catalogue(
        JSON.parse(readFileSync(join(LOCALES, "en.json"), "utf8")) as {
          messages: Record<string, string>;
        },
      ),
    );
    expect(KNOWN.map((level) => levelName(level, t))).toEqual([
      "Minimal",
      "Low",
      "Medium",
      "High",
      "Extra high",
      "Maximum",
    ]);
  });
});
