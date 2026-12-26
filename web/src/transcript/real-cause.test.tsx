import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { frame } from "../test/frames";

import {
  failureCode,
  failureNext,
  failureProvider,
  failureReason,
} from "./failure-copy";
import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const failed = (reason: string, providerMessage?: string) => ({
  code: "provider_error",
  reason,
  providerMessage: providerMessage ?? null,
});
const REFUSED = "The model provider refused the request";
const LATER = "Try again in a few minutes, or choose another model.";
const TROUBLE = "The model server had an error or was overloaded";
const LIMITED = "The model server is limiting requests";
const BROKEN = "The model's answer broke off or couldn't be read";
const AGAIN = "Send the message again, or choose another model.";
const LINK = "The task lost its connection to the agent's server";
const LINK_NEXT =
  "Send the message again; if it happens again, tell an administrator.";
const TOO_LONG = "The conversation is too long for the model";
const CHECK =
  "Choose another model, or run Check on this one in Settings › Administration › Models, which says why.";

// The kinds are what a real installation recorded for each fault of a scripted model server (25 Dec 2026).
describe("WEB-U-780 a run the model ended says the real cause", () => {
  it.each([
    ["http 500", TROUBLE, LATER],
    ["http 502", TROUBLE, LATER],
    ["http 503", TROUBLE, LATER],
    ["http 529", TROUBLE, LATER],
    ["http 408", TROUBLE, LATER],
    ["unavailable", TROUBLE, LATER],
    ["rate_limited", LIMITED, LATER],
    ["http 429", LIMITED, LATER],
    ["stream_cut", BROKEN, AGAIN],
    ["malformed", BROKEN, AGAIN],
    ["tool_args_invalid", BROKEN, AGAIN],
    ["tool_args_cut", BROKEN, AGAIN],
    ["stream_limit", BROKEN, AGAIN],
    ["body_too_large", BROKEN, AGAIN],
    ["io", LINK, LINK_NEXT],
    ["timeout", LINK, LINK_NEXT],
  ])("%s", (reason, says, next) => {
    const run = failed(reason);
    expect(failureReason(run)).toBe(says);
    expect(failureNext(run)).toBe(next);
    // Nobody refused anything, and the small line stays for whoever is asked for help.
    expect(failureReason(run)).not.toBe(REFUSED);
    expect(failureCode(run)).toBe(reason);
    // An administrator can do no more about it than anybody else.
    expect(failureNext(run, undefined, true)).toBe(next);
  });

  it.each([
    [
      "http 401",
      "The model server refused access to this model",
      "Choose another model, or ask an administrator to check this one's key.",
      "Check the model's key in Settings › Administration › Models, or choose another model.",
    ],
    [
      "http 403",
      "The model server refused access to this model",
      "Choose another model, or ask an administrator to check this one's key.",
      "Check the model's key in Settings › Administration › Models, or choose another model.",
    ],
    [
      "tool_catalog_limit",
      "This task has more tools than a request may carry",
      "Start a new task with an agent profile that has fewer tools, or ask an administrator to turn off a connector.",
      "Turn off a connector in Settings › Administration › Connectors, or start a new task with an agent profile that has fewer tools.",
    ],
    [
      "registry",
      "This model's settings aren't valid, so no task can start with it",
      "Choose another model, or ask an administrator to check it.",
      CHECK,
    ],
    [
      "unsupported_protocol",
      "This model's settings aren't valid, so no task can start with it",
      "Choose another model, or ask an administrator to check it.",
      CHECK,
    ],
    [
      "http 400",
      REFUSED,
      "Choose another model for the task, or ask an administrator.",
      CHECK,
    ],
    [
      "http 404",
      REFUSED,
      "Choose another model for the task, or ask an administrator.",
      CHECK,
    ],
  ])(
    "%s: an administrator's step only for administrators",
    (reason, says, person, admin) => {
      const run = failed(reason);
      expect(failureReason(run)).toBe(says);
      expect(failureNext(run)).toBe(person);
      expect(failureNext(run, undefined, true)).toBe(admin);
      expect(person).not.toContain("Settings");
      expect(admin).not.toContain("ask an administrator");
    },
  );

  // Found on 25 Dec 2026: "array too long" about the tools was answered with "Start a new task", which has the same tools.
  it.each([
    [
      "http 400",
      "Invalid 'tools': array too long. Expected an array with maximum length 16, but got an array with length 27 instead.",
    ],
    ["http 400", "Invalid 'user': string too long."],
    [
      "http 400",
      "max_tokens is too large: 9000. This model supports at most 4096 completion tokens.",
    ],
    ["http 400", "Image exceeds maximum size of 5 MB"],
  ])(
    "a long something else isn't a long conversation: %s %s",
    (reason, said) => {
      const run = failed(reason, said);
      expect(failureReason(run)).toBe(REFUSED);
      expect(failureNext(run)).not.toMatch(/new task|summary/);
      expect(failureProvider(run)).toBe(said);
    },
  );

  it.each([
    [
      "rate_limited",
      "Rate limit reached: maximum 30000 tokens per minute",
      LIMITED,
    ],
    [
      "http 529",
      "Overloaded: context size queue too long, tokens waiting",
      TROUBLE,
    ],
    [
      "http 401",
      "Your key's context window is limited",
      "The model server refused access to this model",
    ],
  ])("the kind decides, whatever the words: %s", (reason, said, says) => {
    expect(failureReason(failed(reason, said))).toBe(says);
  });

  // The servers' own sentences for a conversation that is too long, as each words it.
  it.each([
    ["Anthropic", "prompt is too long: 210000 tokens > 200000 maximum"],
    [
      "Anthropic, with the answer's room",
      "input length and `max_tokens` exceed context limit: 198000 + 8192 > 200000, decrease input length or `max_tokens` and try again",
    ],
    ["Bedrock", "Input is too long for requested model."],
    [
      "OpenAI",
      "This model's maximum context length is 8192 tokens. However, your messages resulted in 9000 tokens. Please reduce the length of the messages.",
    ],
    [
      "OpenAI, Responses",
      "Your input exceeds the context window of this model. Please adjust your input and try again.",
    ],
    [
      "Gemini",
      "The input token count (1200000) exceeds the maximum number of tokens allowed (1048576).",
    ],
    [
      "llama.cpp",
      "the request exceeds the available context size, try increasing it",
    ],
    [
      "vLLM",
      "The decoder prompt (length 5000) is longer than the maximum model length of 4096.",
    ],
    ["Ollama", "prompt too long; exceeded max context length by 12 tokens"],
    [
      "Mistral",
      "Prompt contains 40000 tokens and 0 draft tokens, too large for model with 32768 maximum context length",
    ],
    ["Groq", "Please reduce the length of the messages or completion."],
    [
      "xAI",
      "This model's maximum prompt length is 131072 but the request contains 140000 tokens.",
    ],
    [
      "Cohere",
      "too many tokens: total number of tokens in the prompt cannot exceed 4081",
    ],
    ["a server of one's own", "The conversation is too long."],
    ["a code alone", "context_length_exceeded"],
  ])("a conversation that is too long still reads so: %s", (_, said) => {
    for (const reason of ["http 400", "http 422", "protocol"])
      expect(failureReason(failed(reason, said))).toBe(TOO_LONG);
    // The same words with another kind of error decide nothing.
    for (const reason of ["rate_limited", "http 401", "http 529", "stream_cut"])
      expect(failureReason(failed(reason, said))).not.toBe(TOO_LONG);
  });

  it("a request too large for the server needs no words", () => {
    expect(failureReason(failed("http 413"))).toBe(TOO_LONG);
  });

  const page = (role: "admin" | "member", reason: string, said?: string) => {
    const transcript = [
      frame(1, { type: "message.user", text: "Go", attachments: [] }),
      frame(2, { type: "run.started", run_id: "r-1" }),
      frame(3, {
        type: "run.failed",
        run_id: "r-1",
        code: "provider_error",
        reason,
        ...(said ? { provider_message: said } : {}),
      }),
    ].reduce(apply, emptyTranscript());
    const { container } = render(
      <TranscriptView transcript={transcript} admin={role === "admin"} />,
    );
    return container.querySelector(".turn-outcome");
  };

  it.each([
    ["http 529", "Overloaded"],
    ["http 401", "Incorrect API key provided"],
    ["rate_limited", "Slow down"],
    ["http 400", "Invalid 'tools': array too long"],
  ])("keeps the provider's own words on the page: %s", (reason, said) => {
    expect(page("member", reason, said)).toHaveTextContent(
      `The provider said: ${said}`,
    );
  });

  // An environment built before 18.6.3 sends no words with a rate limit: our own sentence alone.
  it("reads whole when an older environment sends no words with a limit", () => {
    const outcome = page("member", "rate_limited");
    expect(outcome?.textContent).toBe(
      "The model server is limiting requests. Try again in a few minutes, or choose another model. Code: rate_limited",
    );
  });

  it("shows each person the step that is theirs", () => {
    expect(page("member", "http 401")).toHaveTextContent(
      "The model server refused access to this model. Choose another model, or ask an administrator to check this one's key. Code: http 401",
    );
    expect(page("admin", "http 401")).toHaveTextContent(
      "The model server refused access to this model. Check the model's key in Settings › Administration › Models, or choose another model. Code: http 401",
    );
  });
});
