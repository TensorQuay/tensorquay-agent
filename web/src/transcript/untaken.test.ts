import { describe, expect, it } from "vitest";

import type { QueuedMessage } from "../protocol/generated/api";

import { emptyTranscript } from "./reducer";
import type { Item, Transcript } from "./types";
import { standing } from "./untaken";

const message = (id: string, change: Partial<QueuedMessage> = {}) =>
  ({
    id,
    text: "Are you there?",
    attachments: [],
    author: { id: "u-me", email: "me@example.invalid" },
    created_at: "2026-12-27T01:00:00Z",
    state: "sent",
    taken: false,
    ...change,
  }) satisfies QueuedMessage;
const turn = (seq: number) =>
  ({ kind: "user", id: `user-${seq}` }) as unknown as Item;
const page = (lastSeq: number, ...items: Item[]): Transcript => ({
  ...emptyTranscript(),
  lastSeq,
  items,
});
const ids = (now: { messages: QueuedMessage[] }) =>
  now.messages.map(({ id }) => id);

// TEST: WEB-U-820
describe("WEB-U-820 what stands at the transcript's end when the list is ahead of the page", () => {
  const stood = { seq: 3, messages: [message("1")] };

  it("keeps a message that was taken until its turn has come, over several lists", () => {
    const first = standing({ items: [], seq: 5 }, page(3), stood);
    expect(ids(first)).toEqual(["1"]);
    const second = standing({ items: [], seq: 8 }, page(4), first);
    expect(ids(second)).toEqual(["1"]);
    // Its turn is the journal's fifth event; the list counts eight.
    expect(
      ids(standing({ items: [], seq: 8 }, page(5, turn(5)), second)),
    ).toEqual([]);
  });

  it("shows one that still waits once, and one taken beside it in its order", () => {
    const both = { seq: 3, messages: [message("1"), message("2")] };
    expect(
      ids(standing({ items: [message("2")], seq: 5 }, page(3), both)),
    ).toEqual(["1", "2"]);
    expect(
      ids(standing({ items: [message("1")], seq: 5 }, page(3), stood)),
    ).toEqual(["1"]);
  });

  it("gives up one that was dropped: it has a line of its own", () => {
    const dropped = message("1", { state: "dropped" });
    expect(ids(standing({ items: [dropped], seq: 5 }, page(3), stood))).toEqual(
      [],
    );
  });

  it("has one put back while an environment starts, also when nobody says that one was lost", () => {
    const held = { ...message("1"), state: "held" as const };
    const list = { items: [held], seq: 3 };
    // As after a restart of the gateway, which no longer counts the losses before it.
    expect(
      ids(standing(list, { ...page(3), sandbox: "creating" }, null)),
    ).toEqual(["1"]);
    expect(ids(standing(list, page(3), null))).toEqual([]);
  });
});
