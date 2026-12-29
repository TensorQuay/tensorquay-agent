import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import en from "../i18n/locales/en.json";
import { english } from "../i18n/translate";
import protocolSchema from "../protocol/generated/protocol.schema.json";
import { frame, runId } from "../test/frames";

import {
  failureCode,
  failureNext,
  failureProvider,
  failureReason,
  knownFailure,
} from "./failure-copy";
import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

/** Every failure code the protocol defines, and those announced but not in this web's schema yet. */
const PENDING = ["reply_cut"];
const codes = [
  ...new Set([
    ...protocolSchema.definitions.ErrorCode.oneOf.map((entry) => entry.const),
    ...PENDING,
  ]),
];

/** Every budget reason the runtime writes, read from its source, so a new one without words fails here. */
function budgetReasons(): string[] {
  const found = new Set<string>();
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (name.endsWith(".rs") && !/tests?\.rs$/.test(name))
        for (const match of readFileSync(path, "utf8").matchAll(
          /ErrorCode::Budget,\s*"([^"]+)"/g,
        ))
          if (match[1]) found.add(match[1]);
    }
  };
  for (const crate of ["tqa-core", "tqa-runtime"])
    walk(join(process.cwd(), "..", "crates", crate, "src"));
  return [...found].sort();
}
const words = (key: string) => (en.messages as Record<string, string>)[key];

// Found on a Mac before 17.0: a failed run showed the raw "budget.output_tokens." in red. Every reason a run can fail
// with reads as what happened and what to do, in plain words; an unknown one never shows raw.
describe("WEB-U-016 every failure in plain words", () => {
  it.each(codes)("has plain words and a next step for %s", (code) => {
    const known = knownFailure(code, "diagnostic detail");
    expect(known, code).not.toBeNull();
    expect(words(known?.reason ?? "")).toBeTruthy();
    expect(words(known?.next ?? "")).toBeTruthy();
    const reason = failureReason({ code, reason: "diagnostic detail" });
    // The plain words, never the diagnostic or a raw code ("busy" may be an English word; "budget.output_tokens" isn't).
    expect(reason).toBe(words(known?.reason ?? ""));
    expect(reason).not.toContain("diagnostic detail");
    if (/[_.]/.test(code)) expect(reason).not.toContain(code);
  });

  it("finds the runtime's budget reasons in its source", () => {
    expect(budgetReasons()).toEqual(
      expect.arrayContaining(["budget.output_tokens", "budget.wall_clock"]),
    );
  });

  it.each(budgetReasons())("words the budget reason %s", (reason) => {
    const known = knownFailure("budget", reason);
    expect(known?.reason).not.toBe("run.budget");
    expect(failureReason({ code: "budget", reason })).not.toContain(reason);
  });

  it("reads a spent output budget in plain words, with what to do", () => {
    const run = { code: "budget", reason: "budget.output_tokens" };
    expect(failureReason(run)).toBe(
      "The reply was cut off at the task's length limit",
    );
    expect(failureNext(run)).toBe(
      "Ask for a shorter answer, or send a message to continue.",
    );
    expect(failureCode(run)).toBeNull();
  });

  // A model server refusing too long an input (llama.cpp's and vLLM's words): its words lead, the next step helps.
  it.each([
    "the request exceeds the available context size, try increasing it",
    "This model's maximum context length is 8192 tokens. However, you requested 9000 tokens.",
    "prompt is too long: 210000 tokens > 200000 maximum",
  ])(
    "says what helps when the server refuses too long an input: %s",
    (said) => {
      const run = {
        code: "provider_error",
        reason: "http 400",
        providerMessage: said,
      };
      expect(failureReason(run)).toBe(
        "The conversation is too long for the model",
      );
      expect(failureNext(run)).toBe(
        "Attach a long text as a file, send it in parts, or choose a model with a larger context window.",
      );
      expect(failureCode(run)).toBe("http 400");
      expect(
        failureNext({ ...run, providerMessage: "Invalid model: gpt-x" }),
      ).toBe("Choose another model for the task, or ask an administrator.");
    },
  );

  // WEB-U-546 (18.2.2; CORE-U-096): on a route whose context window isn't set, the runtime says so in its reason, and
  // the next step names the setting; a set window keeps the words it had.
  it("WEB-U-546 says that setting the model's context window may help when it isn't set", () => {
    const unset = {
      code: "budget",
      reason: "context window exceeded, window not set",
    };
    expect(failureReason(unset)).toBe(
      "The conversation is too long for the model",
    );
    expect(failureNext(unset)).toBe(
      "This model's context window isn't set, so a smaller one is assumed: an administrator can set it in Settings › Models. Or start a new task.",
    );
    expect(
      failureNext({ code: "budget", reason: "context window exceeded" }),
    ).toBe(
      "Attach a long text as a file, send it in parts, or choose a model with a larger context window.",
    );
  });

  // WEB-U-547 (18.2.2; CORE-U-097): a thinking cut the guessed window narrowed names the window's setting, not Max output.
  it("WEB-U-547 a thinking cut narrowed by an unset window says to set the window", () => {
    const narrowed = {
      code: "reply_cut",
      reason:
        "the model spent its whole output limit thinking (4096 tokens) and wrote no answer; 4096 requested; window not set",
    };
    expect(failureReason(narrowed)).toBe(
      "The model spent its whole output limit thinking and wrote no answer",
    );
    expect(failureNext(narrowed)).toBe(
      "This model's context window isn't set, so a smaller one is assumed and left little room for the answer: an administrator can set it in Settings › Models. Or send the message again.",
    );
    expect(
      failureNext({
        code: "reply_cut",
        reason:
          "the model spent its whole output limit thinking (4096 tokens) and wrote no answer; 4096 requested",
      }),
    ).toMatch(/^Send the message again: a cut like this is often a one-off\./);
  });

  // The repeat guard stops at three failures with no change between, or at six in a run: one sentence for both, which
  // keys on the code, never on the runtime's reason text.
  it.each([
    "the same tool call failed three times with no change between",
    "the same tool call failed six times in this run",
  ])(
    "says the runtime's repeated failure in plain words, never its sentence (%s)",
    (reason) => {
      const run = { code: "repeated_failure", reason };
      expect(failureReason(run)).toBe(
        "The agent tried the same step several times and it kept failing",
      );
      expect(failureNext(run)).toBe("Send a message to try another way.");
      expect(failureCode(run)).toBeNull();
    },
  );

  // A text-route run whose retry after a copied-back correction was unreadable too fails on its code, whatever the
  // reason's suffix ("fallback_parse: echo" included): the run's words are the code's, the reason stays out of them.
  it("says a text-route failure on its code, the echo reason included", () => {
    for (const reason of [
      "fallback_parse: echo",
      "fallback_parse: malformed",
    ]) {
      const run = { code: "fallback_parse", reason };
      expect(failureReason(run)).toBe("The model's answer couldn't be used");
      expect(failureNext(run)).toBe(
        "Send the message again, or choose another model.",
      );
    }
  });

  // The same code tells the same story as its "Not sent" notice (failure.agent), with what to do next.
  it.each([
    [
      "runtime_start_failed",
      "The agent stopped while starting",
      "Send a message to try again; if it happens again, ask an administrator to look for the reason in the server's log.",
    ],
    [
      "sandbox_failed",
      "The task's environment couldn't be started",
      "Send the message again; if it fails again, choose another environment or ask an administrator.",
    ],
    // WEB-U-817: sending it again can only fail again, so neither says so.
    [
      "start_memory",
      "The task's environment ran out of memory",
      "Start a new task in the same workspace, or ask an administrator to give this environment more memory.",
    ],
    // WEB-U-846: ended by the system, and the engine didn't say why; the memory is a guess, and a message brings the task
    // back (WEB-U-870).
    [
      "start_killed",
      "The task's environment was ended by the system, most likely because it ran out of memory",
      "Send a message to try again; if it happens again, start a new task in the same workspace, or ask an administrator to give this environment more memory.",
    ],
    [
      "start_history",
      "This task has grown too long for the agent to go on with it",
      "Start a new task in the same workspace: the files are still there.",
    ],
  ])("words %s as its start notice does", (code, reason, next) => {
    const run = { code, reason: "diagnostic detail" };
    expect(failureReason(run)).toBe(reason);
    expect(failureNext(run)).toBe(next);
  });

  // A model call whose route key the gateway couldn't record the use of (GW-I-147): the relay refuses it (503) and the
  // run fails as provider_error. The runtime marks the gateway's own refusal (X-TQA-Gateway-Error) in the reason
  // ("gateway.key_use_unrecorded 503"), so the page says the key's sentence, never "The provider said" (the provider
  // said nothing), the relay's English or a code.
  it("words a model call refused because its key's use couldn't be recorded", () => {
    const run = {
      code: "provider_error",
      reason: "gateway.key_use_unrecorded 503",
      providerMessage:
        "The key could not be used: its use could not be recorded. Try again.",
    };
    expect(failureReason(run)).toBe(
      "The key could not be used because its use could not be recorded",
    );
    expect(failureNext(run)).toBe(
      "Try again in a moment; if it keeps happening, tell an administrator.",
    );
    expect(failureCode(run)).toBeNull();
    expect(failureProvider(run)).toBeNull();
    const transcript = [
      frame(1, { type: "message.user", text: "Summarise it", attachments: [] }),
      frame(2, { type: "run.started", run_id: runId }),
      frame(3, {
        type: "run.failed",
        run_id: runId,
        code: "provider_error",
        reason: run.reason,
        provider_message: run.providerMessage,
      }),
    ].reduce(apply, emptyTranscript());
    const { container } = render(<TranscriptView transcript={transcript} />);
    expect(container.querySelector(".turn-outcome")).toHaveTextContent(
      "The key could not be used because its use could not be recorded. Try again in a moment; if it keeps happening, tell an administrator.",
    );
    expect(container).not.toHaveTextContent(
      /provider said|503|key_use_unrecorded|Try again\.$/,
    );
  });

  it("quotes no provider words on a retry the gateway refused", () => {
    const retried = [
      frame(1, { type: "message.user", text: "Summarise it", attachments: [] }),
      frame(2, { type: "run.started", run_id: runId }),
      frame(3, { type: "step.started", step: 1, attempt: 1 }),
      frame(4, {
        type: "provider.retry",
        attempt: 1,
        reason: "gateway.key_use_unrecorded 503",
        delay_ms: 1000,
        provider_message:
          "The key could not be used: its use could not be recorded. Try again.",
      }),
    ].reduce(apply, emptyTranscript());
    const step = retried.items.find((item) => item.kind === "step");
    expect(step?.kind === "step" && step.retries).toEqual([
      { reason: "gateway.key_use_unrecorded 503", delayMs: 1000 },
    ]);
  });

  // Every code the model relay answers by itself (the gateway's relay/endpoint, request, rate, throttle and forward):
  // our server's refusal in plain words with what to do, never "the provider" and never the code.
  it.each([
    ["unauthorized", 401],
    ["forbidden", 403],
    ["not_found", 404],
    ["invalid_request", 400],
    ["body_too_large", 413],
    ["rate_limited", 429],
    ["restarting", 503],
    ["store_unavailable", 503],
    ["secret_unavailable", 503],
    ["key_use_unrecorded", 503],
    ["upstream_unavailable", 502],
    ["upstream_compressed", 502],
    ["timeout", 504],
    ["configuration", 500],
  ])("words the model relay's own %s", (code, status) => {
    const run = {
      code: "provider_error",
      reason: `gateway.${code} ${status}`,
      providerMessage: "The gateway's own sentence.",
    };
    const known = knownFailure(run.code, run.reason);
    expect(known, code).not.toBeNull();
    expect(words(known?.reason ?? "")).toBeTruthy();
    expect(words(known?.next ?? "")).toBeTruthy();
    expect(failureReason(run)).not.toMatch(/provider|gateway|[0-9]{3}/i);
    // "restarting" may be an English word; "secret_unavailable" isn't.
    if (code.includes("_")) expect(failureReason(run)).not.toContain(code);
    expect(failureCode(run)).toBeNull();
    expect(failureProvider(run)).toBeNull();
  });

  // TEST: WEB-U-782
  it("WEB-U-782 says what a model server that compresses its answers must do", () => {
    const known = knownFailure(
      "provider_error",
      "gateway.upstream_compressed 502",
    );
    expect(words(known?.reason ?? "")).toBe(
      "The model server's answer couldn't be read",
    );
    expect(words(known?.next ?? "")).toBe(
      "Try again in a moment, or choose another model. If it keeps happening, ask an administrator: the model server, or a proxy in front of it, compresses its answers and has to send them uncompressed.",
    );
  });

  // TEST: WEB-U-561
  // The GA check of the published 18.3.2 (2 Dec 2026): the first person, an administrator, was told to "ask an
  // administrator to check the model server", with nothing to say where. The next step now names the check and its page.
  it("WEB-U-561 says where a model server that can't be reached is checked", () => {
    const known = knownFailure(
      "provider_error",
      "gateway.upstream_unavailable 502",
    );
    expect(words(known?.next ?? "")).toBe(
      "Try again in a moment. If it keeps happening, the agent's server can't reach the model server: an administrator can run Check on this model in Settings › Administration › Models, which says why.",
    );
    // A model that took too long keeps its own words.
    expect(knownFailure("provider_error", "gateway.timeout 504")?.next).toBe(
      "fail.gwUpstreamNext",
    );
  });

  it("says our server refused a gateway code it has no words for, with the code after", () => {
    const run = {
      code: "provider_error",
      reason: "gateway.something_new 503",
      providerMessage: "x",
    };
    expect(failureReason(run)).toBe(
      "The agent's server refused the model call",
    );
    expect(failureCode(run)).toBe("something_new");
    expect(failureProvider(run)).toBeNull();
  });

  // Without the gateway's mark, the same word is the provider's own failure (the runtime's LlmError codes).
  it("keeps an unmarked rate limit as the provider's", () => {
    const run = {
      code: "provider_error",
      reason: "rate_limited 429",
      providerMessage: "Slow down",
    };
    expect(failureReason(run)).toBe("The model server is limiting requests");
    expect(failureProvider(run)).toBe("Slow down");
    expect(failureCode(run)).toBe("rate_limited 429");
  });

  // Any other provider failure keeps the provider's own words first (WEB-U-055).
  it("keeps a real provider's own words", () => {
    const run = {
      code: "provider_error",
      reason: "http 400",
      providerMessage: "Invalid model: gpt-x",
    };
    expect(failureProvider(run)).toBe("Invalid model: gpt-x");
    expect(failureCode(run)).toBe("http 400");
  });

  it("shows an unknown code after a plain sentence, never its raw reason", () => {
    const run = { code: "mystery_code", reason: "internal.mystery" };
    expect(failureReason(run)).toBe("The run stopped");
    expect(failureCode(run)).toBe("mystery_code");
    const transcript = [
      frame(1, { type: "message.user", text: "Do it", attachments: [] }),
      frame(2, { type: "run.started", run_id: runId }),
      frame(3, {
        type: "run.failed",
        run_id: runId,
        code: "internal",
        reason: "ignored",
      }),
    ].reduce(apply, emptyTranscript());
    render(<TranscriptView transcript={transcript} />);
    expect(document.body).not.toHaveTextContent("ignored");
    expect(
      screen.getByText("Something went wrong inside the agent."),
    ).toBeVisible();
    expect(english("summary.code", { code: "mystery_code" })).toBe(
      "Code: mystery_code",
    );
  });
});
