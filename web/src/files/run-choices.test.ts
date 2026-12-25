import { expect, it } from "vitest";

import { english } from "../i18n/translate";
import { emptyTranscript } from "../transcript/reducer";
import type { Transcript } from "../transcript/types";

import { runChoices } from "./run-choices";

type Begun = Extract<Transcript["items"][number], { kind: "user" }>;

const begun = (runId: string | null, more: Partial<Begun>): Begun => ({
  kind: "user",
  id: `message-${runId ?? "waiting"}`,
  text: "The gateway's own sentence.\nIts second line.",
  attachments: [],
  at: "2026-12-25T04:00:00Z",
  ...(runId === null ? {} : { runId }),
  ...more,
});

// TEST: WEB-U-749
it("offers a task's runs in order, each by what began it and with its start", () => {
  const started = "2026-12-25T04:00:01Z";
  const run = { startedAt: started } as Transcript["runs"][string];
  const transcript: Transcript = {
    ...emptyTranscript(),
    runs: { "run-1": run },
    items: [
      begun("run-1", { text: "Sort the invoices\nand add them up" }),
      begun("run-2", { wake: true }),
      begun("run-3", { channelWake: true }),
      begun("run-4", { origin: { kind: "watcher", watcher: "w1" } }),
      begun("run-5", { origin: { kind: "task", task: "t1", title: "Sales" } }),
      begun(null, { text: "Not begun yet" }),
    ],
  };

  expect(runChoices(transcript, english)).toEqual([
    { id: "run-1", label: "Sort the invoices", startedAt: started },
    { id: "run-2", label: "New team messages", startedAt: null },
    { id: "run-3", label: "New channel messages", startedAt: null },
    { id: "run-4", label: "Watcher w1", startedAt: null },
    { id: "run-5", label: "From task Sales", startedAt: null },
  ]);
});
