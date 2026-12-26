import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { route } from "../test/routes";

import { toDraft } from "./route-copy";
import { Reasoning } from "./RouteAdvanced";

type Section = Parameters<typeof Reasoning>[0];
const show = (more: Partial<Section["draft"]>) => {
  const section = {
    draft: {
      ...toDraft("local", route("local")),
      reasoning: true,
      reasoningField: "reasoning_effort",
      ...more,
    },
    set: vi.fn(),
    problems: {},
  } as unknown as Section;
  return render(<Reasoning {...section} />);
};

// TEST: WEB-U-791
// The Product Owner typed "max" and the menu said "Maximum" (25 Dec 2026): the form says by which name people see it.
describe("WEB-U-791 a model's thinking levels in its form", () => {
  it("says the name people see, and the word typed where it is another one", () => {
    show({ reasoningAllowed: "low, max , turbo-2," });
    expect(
      screen.getByText("People see: Low · Maximum (max) · turbo-2"),
    ).toBeVisible();
  });

  it("says nothing when every word is shown as typed", () => {
    show({ reasoningAllowed: "low, High, turbo-2" });
    expect(screen.queryByText(/^People see/)).toBeNull();
  });

  it.each([
    ["openai_chat", false],
    ["openai_responses", true],
    ["anthropic_messages", true],
  ] as const)(
    "%s: the request field has no effect there: %s",
    (protocol, said) => {
      show({ protocol, reasoningAllowed: "low" });
      const line = screen.queryByText(/^This protocol has its own place/);
      if (said) expect(line).toBeVisible();
      else expect(line).toBeNull();
    },
  );
});
