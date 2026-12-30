import type { Event, ServerFrame } from "../protocol/generated/protocol";

type Frame = Extract<ServerFrame, { type: "event" }>;
type Failed = Extract<Event, { type: "run.failed" }>;
type Said = Extract<Event, { type: "message.user" }>;

/** One turn of a task as a test tells it: a message, what the agent read, and how its run ended. */
export type TurnStory = {
  text: string;
  attachments?: string[];
  /** Who sent it, when no person did. */
  origin?: NonNullable<Said["origin"]>;
  /** Tools its one step with calls ran: a name, its arguments, and the error of one that failed; the others are ok. */
  calls?: {
    name: string;
    arguments: Record<string, unknown>;
    error?: string;
  }[];
  /** Its answer; a turn that failed or was stopped has none. */
  answer?: string;
  failed?: Partial<Omit<Failed, "type" | "run_id">>;
  stopped?: boolean;
};

/** The frames of whole turns, one after another from `first`, and the sequence each turn's message has. */
export function turns(
  stories: readonly TurnStory[],
  first = 1,
): { frames: Frame[]; at: number[]; last: number } {
  const frames: Frame[] = [];
  const at: number[] = [];
  let seq = first - 1;
  for (const story of stories) {
    const run = `run-${seq + 1}`;
    const add = (event: Event, step: number | null = null, id = run) => {
      seq += 1;
      frames.push({
        type: "event",
        seq,
        run_id: event.type === "message.user" ? null : id,
        step,
        ts: new Date(Date.UTC(2026, 0, 1) + seq * 100).toISOString(),
        event,
      });
      return seq;
    };
    at.push(
      add({
        type: "message.user",
        text: story.text,
        attachments: story.attachments ?? [],
        ...(story.origin ? { origin: story.origin } : {}),
      }),
    );
    add({ type: "run.started", run_id: run });
    const calls = story.calls ?? [];
    if (calls.length > 0) {
      add({ type: "step.started", step: 1, attempt: 1 }, 1);
      const ids = calls.map((_, index) => `call-${run}-${index}`);
      calls.forEach(({ name, arguments: given }, index) =>
        add(
          {
            type: "tool.call",
            call_id: ids[index] ?? "",
            name,
            arguments: given,
          },
          1,
        ),
      );
      add(
        {
          type: "model.completed",
          step: 1,
          attempt: 1,
          finish_reason: "tool_calls",
        },
        1,
      );
      ids.forEach((call_id, index) => {
        const error = calls[index]?.error;
        const status = error ? "error" : "ok";
        add({ type: "tool.start", call_id }, 1);
        add({ type: "tool.end", call_id, status }, 1);
        add(
          { type: "tool.result", call_id, status, content: error ?? "done" },
          1,
        );
      });
      add({ type: "step.completed", step: 1, duration_ms: 10 }, 1);
    }
    if (story.failed) {
      add({
        type: "run.failed",
        run_id: run,
        code: "provider_error",
        reason: "http 400",
        ...story.failed,
      });
      continue;
    }
    if (story.stopped) {
      add({ type: "run.cancelled", run_id: run });
      continue;
    }
    add({ type: "step.started", step: 2, attempt: 1 }, 2);
    add(
      { type: "text.delta", text: story.answer ?? `Answer to ${story.text}` },
      2,
    );
    add(
      { type: "model.completed", step: 2, attempt: 1, finish_reason: "stop" },
      2,
    );
    add({ type: "step.completed", step: 2, duration_ms: 10 }, 2);
    add({ type: "run.completed", run_id: run });
  }
  return { frames, at, last: seq };
}

/** A refusal of the content, in the provider's own words. */
export const refused: NonNullable<TurnStory["failed"]> = {
  failure: "refused",
  provider_message: "This request was refused by our content policy.",
};
