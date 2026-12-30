import { frame } from "./fixtures.mjs";
import { emit, notify } from "./stream.mjs";

const json = (response, status, value) => {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(value));
};
const refuse = (response, status, code) =>
  json(response, status, {
    error: { code, message: "refused", retryable: false },
  });

async function read(request) {
  let text = "";
  for await (const chunk of request) text += chunk;
  return JSON.parse(text || "{}");
}

const isMessage = (value) => value.event?.type === "message.user";
/** The newest message has no run yet, as after a sandbox was lost right behind it. */
const unanswered = (history) =>
  history.findLastIndex(isMessage) >
  history.findLastIndex((value) => value.event?.type === "run.started");
const holds = (parts, seq) =>
  parts.some(({ from, through }) => from <= seq && seq <= through);
/** A message that still waits; one that was sent or dropped stays in the list as well. */
const waits = new Set(["held", "waiting_for_slot"]);
const same = (one, other) => JSON.stringify(one) === JSON.stringify(other);

/**
 * Fixture only: whole turns the task already had, each a message and how its run ended: refused, or away when the model's
 * server was. One that works has no end yet.
 */
function seed(conversation, turns) {
  for (const turn of turns) {
    const { text, attachments = [], reads = [], origin } = turn;
    const { refused, away, works } = turn;
    // Never a name that a run of this front's own takes later (run-1, run-2, …): two runs would show as one.
    const run_id = `run-before-${conversation.history.length + 1}`;
    const add = (event, step = 1) =>
      emit(conversation, {
        ...frame(conversation.history.length + 1, event, step),
        run_id: event.type === "message.user" ? null : run_id,
      });
    add({
      type: "message.user",
      text,
      attachments,
      ...(origin ? { origin } : {}),
    });
    add({ type: "run.started", run_id });
    add({ type: "step.started", step: 1, attempt: 1 });
    if (works) {
      conversation.running = true;
      conversation.run = run_id;
      return;
    }
    reads.forEach((path, index) =>
      add({
        type: "tool.call",
        call_id: `${run_id}-${index}`,
        name: "read_file",
        arguments: { path },
      }),
    );
    if (!refused && !away && reads.length === 0)
      add({ type: "text.delta", text: `Answer to: ${text}` });
    add({
      type: "model.completed",
      step: 1,
      attempt: 1,
      finish_reason: reads.length > 0 ? "tool_calls" : "stop",
    });
    reads.forEach((_, index) => {
      const call_id = `${run_id}-${index}`;
      add({ type: "tool.start", call_id });
      add({ type: "tool.end", call_id, status: "ok" });
      add({ type: "tool.result", call_id, status: "ok", content: "read" });
    });
    add({ type: "step.completed", step: 1, duration_ms: 20 });
    add(
      refused
        ? {
            type: "run.failed",
            run_id,
            code: "provider_error",
            reason: "http 400",
            failure: "refused",
            provider_message: "This request was refused by our content policy.",
          }
        : away
          ? {
              type: "run.failed",
              run_id,
              code: "provider_error",
              reason: "http 503",
              failure: "passing",
            }
          : { type: "run.completed", run_id },
    );
  }
}

/**
 * As the gateway's conversations/left_out.rs (ADR-0048): what a point would leave out, leaving it out, and bringing it
 * back, each refused while something runs, waits, is new or has no answer yet; every open page is told. True when it answered.
 */
export async function leftOutRoute(
  conversation,
  suffix,
  method,
  request,
  response,
  url,
) {
  if (suffix === "/_fixture/turns" && method === "POST") {
    seed(conversation, (await read(request)).turns);
    response.writeHead(204).end();
    return true;
  }
  // Fixture only: how many files changed since any point, as the gateway counted them.
  if (suffix === "/_fixture/files-changed" && method === "POST") {
    conversation.filesChanged = (await read(request)).count;
    response.writeHead(204).end();
    return true;
  }
  const back = suffix === "/history/left-out/bring-back" && method === "POST";
  if (suffix !== "/history/left-out" && !back) return false;
  const kept = conversation.left_out ?? [];
  const message = (seq) =>
    conversation.history.some((value) => value.seq === seq && isMessage(value));
  if (method === "GET") {
    const from = Number(url.searchParams.get("from"));
    if (!message(from)) refuse(response, 404, "not_found");
    else
      json(response, 200, {
        messages: conversation.history.filter(
          (value) =>
            value.seq >= from && isMessage(value) && !holds(kept, value.seq),
        ).length,
        files_changed: conversation.filesChanged ?? null,
      });
    return true;
  }
  if (method !== "PUT" && !back) return false;
  const { from, last_seq, left_out } = await read(request);
  if (conversation.running) refuse(response, 409, "run_active");
  else if ((conversation.held ?? []).some(({ state }) => waits.has(state)))
    refuse(response, 409, "message_waiting");
  else if (last_seq !== (conversation.history.at(-1)?.seq ?? 0))
    refuse(response, 409, "history_changed");
  else if (unanswered(conversation.history))
    refuse(response, 409, "message_unanswered");
  else if (!back && !message(from)) refuse(response, 404, "not_found");
  else {
    // The last part before the point becomes one with it, unless a message that is in lies between.
    const before = left_out.findLast(({ through }) => through < from);
    const joined = conversation.history.some(
      (value) =>
        value.seq > before?.through && value.seq < from && isMessage(value),
    )
      ? undefined
      : before;
    const wanted = back
      ? left_out.filter((part) => from !== undefined && part.from !== from)
      : [
          ...left_out.filter((part) => part.through < from && part !== joined),
          { from: joined?.from ?? from, through: last_seq },
        ];
    if (!same(kept, wanted)) {
      if (!same(kept, left_out)) {
        refuse(response, 409, "history_changed");
        return true;
      }
      conversation.left_out = wanted;
      notify(conversation, {
        type: "history.left_out.changed",
        left_out: wanted,
      });
    }
    json(response, 200, { left_out: wanted });
  }
  return true;
}
