// WEB-U-821: a run that still loads the earlier part of its task says so (run.loading, ADR-0048), until anything else is heard.
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { createElement } from "react";
import { expect, test } from "vitest";

import { parseFrame } from "../protocol/validate";

import { present } from "./present";
import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";
import type { Transcript } from "./types";

const LOADING = "Loading the earlier part of this task…";
const WORKING = "Working…";
const at = "2026-12-27T00:00:00Z";
const event = (seq: number, run_id: string | null, body: object) =>
  parseFrame(
    JSON.stringify({
      type: "event",
      seq,
      run_id,
      step: null,
      ts: at,
      event: body,
    }),
  );
const heard = (state: Transcript, ...frames: ReturnType<typeof parseFrame>[]) =>
  frames.reduce(apply, state);
const line = (state: Transcript) => present(state).at(-1)?.activityLabel;

const begun = () =>
  heard(
    emptyTranscript(),
    event(1, null, {
      type: "message.user",
      text: "another way",
      attachments: [],
    }),
    event(2, "r-1", { type: "run.started", run_id: "r-1" }),
  );
const loading = (run_id = "r-1") =>
  parseFrame(JSON.stringify({ type: "run.loading", run_id }));

test("the live line says that the earlier part is being loaded, and says it again", () => {
  expect(loading().type).toBe("run.loading");
  const state = begun();
  expect(line(state)).toBe(WORKING);
  const told = heard(state, loading());
  expect(line(told)).toBe(LOADING);
  expect(line(heard(told, loading()))).toBe(LOADING);
  expect(told.lastSeq).toBe(state.lastSeq);
});

test("a word about another run changes nothing", () => {
  expect(line(heard(begun(), loading("r-9")))).toBe(WORKING);
});

test.each([
  [
    "the first step",
    event(3, "r-1", { type: "step.started", step: 1, attempt: 1 }),
  ],
  [
    "a runtime that connected again, or was lost",
    parseFrame(
      JSON.stringify({
        type: "session.ready",
        conversation_id: "c-1",
        resumed: true,
        sandbox: { backend: "docker", state: "failed" },
      }),
    ),
  ],
  [
    "a failure outside the journal",
    parseFrame(
      JSON.stringify({
        type: "error",
        code: "sandbox_failed",
        message: "x",
        retryable: true,
      }),
    ),
  ],
])("%s ends it", (_what, next) => {
  const state = heard(begun(), loading(), next);
  expect(state.loading).toBeNull();
  expect(line(state)).not.toBe(LOADING);
});

test.each(["run.cancelled", "run.completed"])(
  "%s ends it with the run",
  (type) => {
    const state = heard(
      begun(),
      loading(),
      event(3, "r-1", { type, run_id: "r-1" }),
    );
    expect(state.loading).toBeNull();
    expect(line(state)).not.toBe(LOADING);
  },
);

test("nobody thinks while it loads: the line stands alone, open and folded", async () => {
  render(
    createElement(TranscriptView, { transcript: heard(begun(), loading()) }),
  );
  const group = await screen.findByRole("group", { name: "Activity" });
  expect(group).toHaveTextContent(LOADING);
  expect(group).not.toHaveTextContent("Thinking…");
  fireEvent.click(within(group).getByRole("button"));
  expect(group.querySelector(".activity-heading-live")).toHaveTextContent(
    LOADING,
  );
  cleanup();
  render(createElement(TranscriptView, { transcript: begun() }));
  expect(
    await screen.findByRole("group", { name: "Activity" }),
  ).toHaveTextContent("Thinking…");
});
