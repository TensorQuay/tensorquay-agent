import { readFileSync } from "node:fs";

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { turns, type TurnStory } from "../test/turns";
import "../transcript/failure-table";
import { present } from "../transcript/present";
import { apply, emptyTranscript } from "../transcript/reducer";
import type { Transcript } from "../transcript/types";

import { RefusedNext } from "./RefusedNext";

afterEach(cleanup);

const TOO_LONG =
  "Attach a long text as a file, send it in parts, or choose a model with a larger context window.";
const GENERAL = "Go back and change the message, or choose another model.";
const LENGTH =
  "This model's maximum context length is 8192 tokens. However, your messages resulted in 9120 tokens.";
const POLICY = "This request was refused by our content policy.";
const PICTURE = "This model does not support image input.";

/** What the page advises after the last of these turns, for both kinds of reader; `leftOut` is a turn that is left out. */
function advice(stories: readonly TurnStory[], leftOut?: number) {
  const transcript = turns(stories).frames.reduce<Transcript>(
    apply,
    emptyTranscript(),
  );
  const all = present(transcript);
  const index = all.length - 1;
  const part = { from: 1, through: 2 };
  const out = all.map((_, place) => (place === leftOut ? part : null));
  const said = (admin: boolean) => {
    const { container, unmount } = render(
      <RefusedNext {...{ turns: all, index, out, admin }} />,
    );
    const text = container.textContent;
    unmount();
    return text;
  };
  return { person: said(false), admin: said(true), turn: all[index]! };
}
const both = (text: string) => ({ person: text, admin: text });

/** The statuses that the server marks as a refusal of the content, from its own code. */
const statuses = [
  .../const CONTENT_STATUSES: \[u16; \d+\] = \[([^\]]+)\]/
    .exec(readFileSync("../crates/tqa-llm/src/error.rs", "utf8"))![1]!
    .matchAll(/\d+/g),
].map(([status]) => status);

// TEST: WEB-U-925
// Found on 30 Dec 2026 on a real installation (WEB-E2E-028): since a person can go back, every refusal got the general
// sentence, also one whose cause the page knows and had better advice for.
describe("WEB-U-925 a refusal with advice of its own keeps it", () => {
  /** By the reason and the provider's words; every status that the server marks as refused has its row. */
  const rows: [reason: string, words: string | undefined, says: string][] = [
    ["http 400", LENGTH, TOO_LONG],
    ["http 400", POLICY, GENERAL],
    ["http 400", PICTURE, GENERAL],
    ["http 400", undefined, GENERAL],
    ["http 413", LENGTH, TOO_LONG],
    ["http 413", undefined, TOO_LONG],
    ["http 415", PICTURE, GENERAL],
    ["http 415", undefined, GENERAL],
    ["http 422", LENGTH, TOO_LONG],
    ["http 422", POLICY, GENERAL],
    ["http 451", POLICY, GENERAL],
    // Refused inside the answer, where the server goes by its code's words.
    ["protocol", LENGTH, TOO_LONG],
    ["protocol", POLICY, GENERAL],
    ["protocol", undefined, GENERAL],
    // A reason that this page doesn't know.
    ["something new", undefined, GENERAL],
  ];

  it.each(rows)("%s, %s", (reason, words, says) => {
    const said = advice([
      { text: "Good" },
      {
        text: "Sum up",
        failed: {
          failure: "refused",
          reason,
          ...(words ? { provider_message: words } : {}),
        },
      },
    ]);
    expect(said).toMatchObject(both(says));
  });

  it("has a row for every status that the server marks as refused", () => {
    expect(statuses.length).toBeGreaterThan(0);
    for (const status of statuses)
      expect(rows.map(([reason]) => reason)).toContain(`http ${status}`);
  });

  // The server marks none of these as refused today; were one marked so, its advice would still stand.
  it.each([
    [
      "budget",
      "context window exceeded, window not set",
      "This model's context window isn't set, so a smaller one is assumed: an administrator can set it in Settings › Models. Or start a new task.",
    ],
    ["budget", "context window exceeded", TOO_LONG],
    ["provider_error", "gateway.body_too_large 413", TOO_LONG],
  ] as const)("%s, %s", (code, reason, says) => {
    const failed = { failure: "refused", code, reason } as const;
    expect(advice([{ text: "Sum up", failed }])).toMatchObject(both(says));
  });

  it("gives an administrator the advice that is theirs", () => {
    const { person, admin, turn } = advice([
      {
        text: "Sum up",
        failed: { failure: "refused", reason: "tool_catalog_limit" },
      },
    ]);
    expect(turn.outcome!.admin).not.toBe(turn.outcome!.next);
    expect({ person, admin }).toEqual({
      person: turn.outcome!.next,
      admin: turn.outcome!.admin,
    });
  });

  it("keeps it after a file was read, which the general advice would name", () => {
    const calls = [{ name: "read_file", arguments: { path: "long.txt" } }];
    const failed = {
      failure: "refused",
      reason: "http 400",
      provider_message: LENGTH,
    } as const;
    expect(advice([{ text: "Sum up", calls, failed }])).toMatchObject(
      both(TOO_LONG),
    );
  });

  it("still advises to go further back once it is refused again behind a left-out part", () => {
    const failed = {
      failure: "refused",
      reason: "http 400",
      provider_message: LENGTH,
    } as const;
    const said = advice(
      [{ text: "Good" }, { text: "One", failed }, { text: "Two", failed }],
      1,
    );
    expect(said).toMatchObject(
      both(
        "Refused again. The words it minds may stand earlier: go back further.",
      ),
    );
  });
});
