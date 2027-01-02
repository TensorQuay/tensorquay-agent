import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { ApiError } from "../api/error";
import { english } from "../i18n/translate";
import protocolSchema from "../protocol/generated/protocol.schema.json";
import { ready } from "../test/frames";

import {
  actionFailure,
  failureSentence,
  notSentMessage,
  requestFailureMessage,
} from "./action-failure";
import { knownFailure } from "./failure-keys";
import { startFailure } from "./not-started";
import { noticeText } from "./notice-copy";
import { apply, emptyTranscript } from "./reducer";

/** Every error code the protocol defines: a stream's error frame can carry any of them. */
const codes = protocolSchema.definitions.ErrorCode.oneOf.map(
  (entry) => entry.const,
);
/** The send route's refusals a person can meet (openapi's POST …/messages), and the request's own failures. */
const refusals = [
  "conversation_deleted",
  "not_found",
  "workspace_not_ready",
  "workspace_copy_failed",
  "messages_waiting",
  "workspace_busy",
  "body_too_large",
  "unauthorized",
  "session_required",
  "forbidden",
  "idempotency_key_reused",
  "invalid_request",
  "attachment_missing",
  "template_unavailable",
  "desktop_needs_docker",
  "profile_unusable",
  "model_settings_invalid",
  "model_gone",
  "network",
  "timeout",
];
/** The bare words this test retires. */
const BARE = "something went wrong";
const UNKNOWN =
  "The gateway refused this for a reason this page doesn't recognise. Reload the page and retry; if it happens again, ask an administrator.";

// WEB-U-236 (a pass over the pages before 17.0): "something went wrong" never shows alone. Every code a person can
// meet reads as what happened and what to do, in the words the transcript uses for the same failure, and a code this
// page doesn't know still says what to do.
describe("WEB-U-236 every error a person can meet in its own words", () => {
  it.each(codes)(
    "words the stream's %s as the transcript does, never as an unknown",
    (code) => {
      const failure = actionFailure(code);
      expect(failure).toEqual(knownFailure(code, ""));
      const sentence = failureSentence(failure, english);
      expect(sentence).not.toBe(UNKNOWN);
      expect(sentence).not.toContain(BARE);
      if (/_/.test(code)) expect(sentence).not.toContain(code);
    },
  );

  it.each(refusals)(
    "words the send route's %s, never as an unknown",
    (code) => {
      const sentence = requestFailureMessage(
        new ApiError(409, code, "Private diagnostic"),
        english,
      );
      expect([UNKNOWN, BARE]).not.toContain(sentence);
      expect(sentence).not.toContain("Private diagnostic");
      expect(sentence).not.toContain(code);
    },
  );

  // F172, tried on a real installation on 25 Dec 2026: both advised waiting, for another run and for a copy that had failed.
  it("WEB-U-794 says what helps when waiting alone doesn't", () => {
    const words = (code: string) =>
      failureSentence(actionFailure(code), english);
    expect(words("messages_waiting")).toBe(
      "Too many messages are waiting in this task. Remove one, or wait until the agent has read some.",
    );
    expect(words("workspace_copy_failed")).toBe(
      "The copy of these files failed. Start a new task and choose other files.",
    );
    // One still being made passes, as before.
    expect(words("workspace_not_ready")).toBe(
      "The task's files aren't ready yet. Wait a moment, then send the message again.",
    );
  });

  // F310 (27 Dec 2026): "ask its owner to share it with you" sent people to a sharing of tasks that isn't there, and a
  // Desktop where none can run was a reason this page didn't recognise.
  it("WEB-U-845 says true things of somebody else's task and of a Desktop where none runs", () => {
    const words = (code: string) =>
      failureSentence(actionFailure(code), english);
    expect(words("forbidden")).toBe(
      "This task belongs to somebody else. Tasks can't be shared; a workspace can.",
    );
    expect(words("desktop_needs_docker")).toBe(
      "A Desktop can't run in this task: Desktops run only in Docker, and this task doesn't. Choose another environment here, or a Desktop in a new task with a new workspace.",
    );
  });

  it("says what to do about a code this page doesn't know", () => {
    expect(
      failureSentence(actionFailure("a_code_from_a_newer_gateway"), english),
    ).toBe(UNKNOWN);
    expect(
      requestFailureMessage(
        new ApiError(409, "a_code_from_a_newer_gateway", "Private diagnostic"),
        english,
      ),
    ).toBe(UNKNOWN);
  });

  it("shows the same words as the banner and after Not sent", () => {
    const state = apply(apply(emptyTranscript(), ready), {
      type: "error",
      code: "io",
      message: "Private diagnostic",
      retryable: true,
    });
    const sentence = failureSentence(
      knownFailure("io", "") ?? actionFailure(""),
      english,
    );
    expect(state.banner && noticeText(state.banner)).toBe(sentence);
    expect(notSentMessage(sentence, english)).toBe(`Not sent. ${sentence}`);
  });

  it("shows nothing for a sequence gap, which the store mends by itself", () => {
    const state = apply(apply(emptyTranscript(), ready), {
      type: "error",
      code: "seq_gap",
      message: "",
      retryable: true,
    });
    expect(state.banner).toBeNull();
  });

  it("keeps no bare 'something went wrong' in any catalogue", () => {
    const directory = join(process.cwd(), "src", "i18n", "locales");
    for (const name of readdirSync(directory)) {
      const catalogue = JSON.parse(
        readFileSync(join(directory, name), "utf8"),
      ) as { messages: Record<string, string> };
      expect(Object.keys(catalogue.messages), name).not.toContain(
        "failure.generic",
      );
    }
  });

  // WEB-U-622: a proxy answers for a gateway that restarts. The gateway refused nothing, and the message may have arrived.
  it("words a proxy's answer as a lost connection, never as the gateway's refusal", () => {
    const words = (status: number, code: string) =>
      requestFailureMessage(new ApiError(status, code, "x"));
    const lost = words(0, "network");
    expect(lost).toBe(
      "The connection was lost. Retry to check whether your message arrived.",
    );
    for (const status of [500, 502, 503, 504])
      expect(words(status, "invalid_response")).toBe(lost);
    expect(words(200, "invalid_response")).not.toBe(lost);
    expect(words(503, "sandbox_failed")).not.toBe(lost);
  });
});

// WEB-U-822: every cause the protocol knows has words by who can help; one more there fails here until it has some.
describe("WEB-U-822 a failed start's words by who can help", () => {
  const causes = protocolSchema.definitions.StartCause.oneOf.map(
    (entry) => entry.const,
  );
  it("has a group for every cause, and only those", () => {
    const groups = Object.fromEntries(
      causes.map((cause) => [
        cause,
        knownFailure(startFailure("sandbox_failed", cause), "")?.reason,
      ]),
    );
    expect(groups).toEqual({
      memory: "fail.memory",
      killed: "fail.killed",
      history: "fail.historyFull",
      too_old: "fail.environment",
      image: "fail.environment",
      setting: "fail.environment",
      environment: "fail.environment",
      engine: "fail.server",
      host: "fail.server",
      network: "fail.server",
      agent_settings: "fail.server",
      slow: "fail.slowStart",
      no_answer: "fail.slowStart",
    });
    expect(startFailure("runtime_start_failed", null)).toBe(
      "runtime_start_failed",
    );
  });

  it("never sends an administrator to an administrator", () => {
    for (const cause of ["image", "host", "slow"]) {
      const failure = actionFailure(startFailure("sandbox_failed", cause));
      expect(failureSentence(failure)).toMatch(/an administrator/);
      expect(failureSentence(failure, english, true)).not.toMatch(
        /an administrator/,
      );
    }
  });
});

// TEST: WEB-U-887
// Found on 29 Dec 2026 by a reading of the join: "too old" is one word of the gateway for two things, and a list may name a
// cause that is newer than the page.
describe("WEB-U-887 a cause never says more than is true", () => {
  const words = (code: string, cause: string | null, leftOut = false) =>
    failureSentence(actionFailure(startFailure(code, cause, leftOut)));

  it("speaks of what was left out only where something is", () => {
    expect(words("sandbox_failed", "too_old")).not.toMatch(
      /leave out|left out/,
    );
    expect(words("sandbox_failed", "too_old", true)).toMatch(/left out/);
    // The gateway's own code for it always means that.
    expect(words("runtime_too_old", "too_old")).toMatch(/left out/);
  });

  it("says an unknown cause as a start that failed, not as a refusal", () => {
    expect(words("sandbox_failed", "of_tomorrow")).toBe(
      words("sandbox_failed", null),
    );
    expect(words("sandbox_failed", "of_tomorrow")).not.toMatch(/refused/);
    // A code that is no start's stays what it was.
    expect(actionFailure("of_tomorrow").reason).toBe("refuse.unknown");
  });
});
