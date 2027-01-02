import type { MessageKey } from "../i18n/translate";

/** A wait shorter than this is over before its countdown is read. */
const COUNTED_MS = 3000;

/** Whether a retry waits for a busy server long enough to count down (WEB-U-958). */
export const waitsForBusy = (reason: string, delayMs: number) =>
  delayMs >= COUNTED_MS &&
  /^(rate_limited|unavailable|http (429|503|529))$/.test(reason);

/** The same, as a phrase inside the step's summary line ("the model was slow, retried twice"). */
export function retryShort(reason: string): MessageKey {
  const long = retryWords(reason);
  return `retryShort.${long.slice("retry.".length)}` as MessageKey;
}

/**
 * A turn's retries for a tooltip: each reason's words once, in order, then the runtime's codes once each, which only
 * follow a "Details:" label (WEB-U-304: a bare "fallback_parse: malformed" read as the explanation).
 */
export function retryDetails(reasons: string[]): {
  words: MessageKey[];
  codes: string[];
} {
  return {
    words: [...new Set(reasons.map(retryWords))],
    codes: [...new Set(reasons)],
  };
}

/**
 * Why a model request was retried, in the reader's words (UI-GUIDELINES §10): the runtime's code ("http 503",
 * "fallback_parse: schema") stays in a tooltip, after its words. A code this web doesn't know reads as a failed request.
 */
export function retryWords(reason: string): MessageKey {
  // The text route refused a reply that was only its own correction sentence, copied back: not unreadable, but the
  // model answering with our instruction (the runtime's exact reason; any other fallback_parse reads as unreadable).
  if (reason === "fallback_parse: echo") return "retry.echo";
  const code = reason.split(/[ :]/, 1)[0] ?? "";
  switch (code) {
    case "http":
    // A refusal the server put inside its answer (CORE-U-102).
    case "protocol":
      return "retry.http";
    case "rate_limited":
      return "retry.rateLimited";
    case "unavailable":
      return "retry.unavailable";
    case "timeout":
      return "retry.timeout";
    // Alive, and not a word in the time it has (CORE-E-085): it wasn't slow to answer, so it isn't a timeout's words.
    case "no_first_word":
      return "retry.noFirstWord";
    case "stream_cut":
      return "retry.streamCut";
    case "malformed":
    case "tool_args_invalid":
    case "tool_args_cut":
    case "fallback_parse":
      return "retry.unreadable";
    case "io":
      return "retry.unreachable";
    case "native_tools":
      return "retry.hiddenCall";
    // The runtime's link to the gateway dropped, or the gateway refused the call because it was restarting (WEB-U-709).
    case "gateway_link":
    case "gateway.restarting":
      return "retry.gatewayLink";
    // The model answered with nothing (WEB-U-364): not a failed request, and nothing refused it.
    case "empty_response":
      return "retry.empty";
    default:
      return "retry.failed";
  }
}
