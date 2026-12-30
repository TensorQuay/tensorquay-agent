import { connectorName } from "../transcript/connector-name";
import { argument } from "../transcript/tool-results";
import type { ToolView, Transcript } from "../transcript/types";

import { HELPER_STARTED } from "./decisions";
import type { Seen } from "./go-back";
import { partAt, seqOf } from "./parts";

/** The agent's calls that put something outside the task, which going back doesn't take away. */
const SENT: ReadonlySet<string> = new Set(["channel_post", "send_to_task"]);
const MEMORY = /^(?:\/workspace\/|\.\/)?\.memory\/(.+)$/;

/** A connector's call that did something, or may have: it was answered, or its answer didn't come in time. */
const acted = ({ status, result }: ToolView) =>
  status === "ok" || /^(?:connector_)?timeout: /.test(result ?? "");

/** What a point would leave out, by what the page has shown its person, and what of it stays as it is. */
export type Would = {
  messages: number;
  /** Whether something was posted in a channel or sent to another task. */
  sent: boolean;
  /** Connectors that the agent used there, by name. A call doesn't say whether it only read. */
  connectors: string[];
  /** When the first message there came to the agent; null when there is none. */
  since: string | null;
  /** Whether helpers were started there: the agent forgets them (their team has ended, or there is no such point). */
  helpers: boolean;
  /** Notes in the long-term memory that were written there: every later run reads them. */
  notes: string[];
};

/** Reads it from the page's own transcript, up to what was seen. */
export function wouldLeaveOut(
  transcript: Transcript,
  from: number,
  seen: Seen,
): Would {
  let messages = 0;
  let inside = false;
  let since: string | null = null;
  const tools: ToolView[] = [];
  for (const item of transcript.items) {
    if (item.kind === "user") {
      const seq = seqOf(item.id);
      inside =
        seq >= from &&
        seq <= seen.last_seq &&
        partAt(seen.left_out, seq) === null;
      if (inside) {
        messages += 1;
        since ??= item.at;
      }
    } else if (inside && item.kind === "step")
      tools.push(...Object.values(item.tools));
  }
  const done = tools.filter(({ status }) => status === "ok");
  const notes = done.flatMap((tool) => {
    if (tool.name !== "write_file" && tool.name !== "edit_file") return [];
    const path = argument(tool, "path");
    const name = typeof path === "string" ? MEMORY.exec(path)?.[1] : undefined;
    return name ? [name] : [];
  });
  const connectors = tools
    .filter(acted)
    .flatMap(({ name }) => connectorName(name)?.connector ?? []);
  return {
    messages,
    connectors: [...new Set(connectors)],
    since,
    sent: done.some(({ name }) => SENT.has(name)),
    helpers: done.some(({ name }) => name === HELPER_STARTED),
    notes: [...new Set(notes)],
  };
}
