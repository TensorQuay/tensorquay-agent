import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { QueuedMessage } from "../protocol/generated/api";
import { holdsBack } from "../transcript/not-started";

import type { Going } from "./go-back";
import { useGoBack } from "./going-back";

const listed = (cause?: string) =>
  ({ id: "7", text: "Two new lines.", state: "held", cause }) as QueuedMessage;
const goBack = (team: Going["task"]["team"]) =>
  renderHook(() =>
    useGoBack(
      { task: { id: "t-1", team }, waits: false, works: false } as Going,
      { current: null },
    ),
  ).result.current;

// TEST: WEB-U-888
// Found on 29 Dec 2026 by a reading of the join: the page refused what the gateway allows, and offered no way round.
describe("WEB-U-888 the page keeps nobody from going back where the gateway wouldn't", () => {
  it("isn't held back by reports that wait for room in the workspace", () => {
    expect(holdsBack([listed("workspace_quota")])).toBe(false);
    expect(holdsBack([])).toBe(false);
    expect(holdsBack([listed("workspace_quota"), listed()])).toBe(true);
    expect(holdsBack([listed()])).toBe(true);
  });

  it("leaves it to the gateway once agent teams are switched off", () => {
    expect(goBack(null)?.teamEnded).toBe(true);
    const lead = { role: "lead", id: "a", round: 1 } as const;
    expect(goBack({ ...lead, state: "ended" })?.teamEnded).toBe(true);
    expect(goBack({ ...lead, state: "running" })?.teamEnded).toBe(false);
  });
});
