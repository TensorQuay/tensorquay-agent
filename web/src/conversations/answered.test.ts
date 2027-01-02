import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import type { Conversation } from "../protocol/generated/api";

import { keepAnswered } from "./answered";

const task = {
  id: "t-1",
  title: "Prices",
  model_route: "local",
} as Conversation;
const parts = [{ from: 3, through: 9 }] as NonNullable<
  Conversation["left_out"]
>;
const known = (cache: QueryClient) =>
  cache.getQueryData<Conversation>(["conversation", "t-1"]);

// TEST: WEB-U-886
// Found on 29 Dec 2026 by a reading of the join: the answer to a change of the model, the title or the environment is the bare
// task; what is left out comes only with the task's own read. Taken as it was, the fold and its Bring back were gone, and the
// person believed that the agent sees those messages again.
describe("WEB-U-886 a changed task keeps what the page knew of what is left out", () => {
  it("keeps it over an answer that says nothing of it", () => {
    const cache = new QueryClient();
    cache.setQueryData(["conversation", "t-1"], { ...task, left_out: parts });
    keepAnswered(cache, { ...task, model_route: "another" });
    expect(known(cache)?.model_route).toBe("another");
    expect(known(cache)?.left_out).toEqual(parts);
  });

  it("takes the answer's own word where it has one, also that nothing is", () => {
    const cache = new QueryClient();
    cache.setQueryData(["conversation", "t-1"], { ...task, left_out: parts });
    keepAnswered(cache, { ...task, left_out: [] });
    expect(known(cache)?.left_out).toEqual([]);
  });

  it("invents nothing for a task it didn't know, or that had none", () => {
    const cache = new QueryClient();
    keepAnswered(cache, task);
    expect(known(cache)).toEqual(task);
    cache.setQueryData(["conversation", "t-1"], task);
    keepAnswered(cache, { ...task, title: "New" });
    expect(known(cache)).not.toHaveProperty("left_out");
  });
});
