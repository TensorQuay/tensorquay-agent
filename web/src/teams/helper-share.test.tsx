import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { Team } from "../protocol/generated/api";
import { helper, team } from "../test/teams";

import { LeadTeam } from "./TeamOnPage";

vi.mock("next/navigation", () => ({ useRouter: () => ({ push: vi.fn() }) }));

/** The rows of All helpers, opened from the strip as a person opens it. */
function rows(given: Team) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <LeadTeam team={given} leadStopped={false} />
    </QueryClientProvider>,
  );
  fireEvent.click(screen.getByRole("button", { name: "All helpers" }));
  const sheet = screen.getByRole("dialog", { name: "All helpers" });
  return within(sheet).getAllByRole("listitem");
}

const round = (number: number, spent: number): Team["rounds"][number] => ({
  round: number,
  started_at: "2026-10-02T20:00:00Z",
  ended_at: null,
  stop_reason: null,
  budget: { tokens: 2_000_000, spent },
});

// WEB-U-862: a helper's tokens count every round of its team, but its share was taken of the current round's use alone:
// from round 2 on, All helpers said 100% and 33% where 35% and 12% are true.
describe("WEB-U-862 a helper's share is of the team's work in every round", () => {
  it("takes the share of all rounds in round 2", () => {
    const [tallier, checker] = rows(
      team({
        round: 2,
        budget: { tokens: 2_000_000, spent: 360 },
        rounds: [round(1, 660), round(2, 360)],
        tokens_all_rounds: 1020,
        helpers: [
          helper(1, "tallier", { state: "done", tokens: 360, round: 2 }),
          helper(2, "checker", { state: "done", tokens: 120, round: 1 }),
        ],
      }),
    );
    expect(tallier).toHaveTextContent("35% of the team's work so far");
    expect(checker).toHaveTextContent("12% of the team's work so far");
  });

  it("keeps the share of a team in its first round", () => {
    const [only] = rows(
      team({
        budget: { tokens: 2_000_000, spent: 400 },
        rounds: [round(1, 400)],
        tokens_all_rounds: 400,
        helpers: [helper(1, "tallier", { state: "done", tokens: 100 })],
      }),
    );
    expect(only).toHaveTextContent("25% of the team's work so far");
  });
});
