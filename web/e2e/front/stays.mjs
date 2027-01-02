/** Runs that stay in their first step until the test ends: the message each is asked for with, and what it stays at. */

/** The message whose run thinks, and goes on thinking (WEB-U-123). */
export const THINK = "Think it over for a while.";
/** The message whose run waits for a busy model server (WEB-E2E-406). */
export const BUSY = "Ask the busy model server.";
/** The message whose run is told that its time is nearly up, and works on (WEB-E2E-407). */
export const NEARLY_UP = "Work until the time is nearly up.";
/** The message whose run waits for a model server that writes nothing (WEB-E2E-406). */
export const SILENT = "Ask the silent model server.";

const STAYS = {
  // Nothing at all after the step began.
  [SILENT]: null,
  [THINK]: {
    type: "reasoning.delta",
    text: "The totals come from three sheets; I'll compare them first.",
  },
  [BUSY]: {
    type: "provider.retry",
    attempt: 1,
    reason: "rate_limited",
    delay_ms: 30_000,
    provider_message: "All places are taken",
  },
  [NEARLY_UP]: {
    type: "budget.warning",
    budget: "wall_clock",
    used: 1460,
    limit: 1800,
  },
};

/** The frames of a run asked for with `text`, cut after the event it stays at; any other message's are left alone. */
export function stay(text, values) {
  if (!Object.hasOwn(STAYS, text)) return;
  const event = STAYS[text];
  const at = values.findIndex((value) => value.event.type === "step.started");
  const { seq } = values[0];
  values.splice(
    at + 1,
    values.length,
    ...(event ? [{ ...values[at], event }] : []),
  );
  for (const [index, value] of values.entries()) value.seq = seq + index;
}
