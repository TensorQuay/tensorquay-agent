import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { TurnView } from "../transcript/present";

import type { GoBack } from "./go-back";
import { GoBackButton } from "./GoBackButton";

afterEach(cleanup);

// TEST: WEB-U-913
// Found on 30 Dec 2026 by a review: the button of every finished turn walked through the whole task, at every word of an
// answer. In a task of a thousand turns that is a million looks for each word.
describe("WEB-U-913 the buttons that go back cost a long task no more than one look a turn", () => {
  const story = (count: number) => {
    const looks = { count: 0 };
    const turns = Array.from({ length: count }, (_, index) => {
      const turn = {
        id: `user-${index * 10 + 1}`,
        prompt: {
          kind: "user",
          id: `user-${index * 10 + 1}`,
          text: `Q${index}`,
        },
        activities: [],
        lastCalls: [],
        failure: null,
      };
      return Object.defineProperty(turn, "status", {
        get: () => {
          looks.count += 1;
          return "completed";
        },
      }) as unknown as TurnView;
    });
    return { turns, looks };
  };
  const buttons = (count: number, why: GoBack["why"]) => {
    const { turns, looks } = story(count);
    const ask = vi.fn();
    const goBack = { why, teamEnded: true, ask } as unknown as GoBack;
    const out = turns.map(() => null);
    render(
      turns.map((turn, index) => (
        <GoBackButton key={turn.id} {...{ turns, index, out, goBack }} />
      )),
    );
    return { looks, ask };
  };

  it("while an answer is written, and while nothing goes on", () => {
    for (const why of ["working", null] as const) {
      const few = buttons(50, why).looks.count;
      cleanup();
      const many = buttons(400, why).looks.count;
      cleanup();
      expect(few).toBeGreaterThan(0);
      // Eight times the turns: eight times the looks, not sixty-four.
      expect(many / few).toBeLessThan(10);
    }
  });

  it("and a press still says every answer that goes", () => {
    const { ask } = buttons(5, null);
    screen.getAllByRole("button")[1]!.click();
    expect(ask).toHaveBeenCalledWith(
      expect.objectContaining({ from: 21, answers: ["Q2", "Q3", "Q4"] }),
    );
  });
});
