import type { TaskEgressRefusal } from "../protocol/generated/api";
import type { ErrorTarget } from "../protocol/generated/protocol";

import { blockedAccess, destination } from "./egress";
import { message, type Copy } from "./notice-copy";
import "./refused-catalogue";
import type { Item, StepView, Transcript } from "./types";

/** One address of one run, however it was written: the gateway keeps it in lower case and without a last dot. */
const site = (runId: string | null, { host, port }: ErrorTarget) =>
  `${runId ?? ""} ${host.toLowerCase().replace(/\.+$/, "")} ${port}`;

/** A refused site with its own reason; one this page doesn't know (a newer gateway's) names the site alone. */
export function refusedSite(row: TaskEgressRefusal): Copy {
  const values = { destination: destination(row) };
  switch (row.reason) {
    case "not_listed":
      return message("refusedSite.notListed", values);
    case "private":
      return message("refusedSite.private", values);
    case "disabled":
      return message("refusedSite.disabled", values);
    case "internal_forbidden":
      return message("refusedSite.internalForbidden", values);
    case "internal_unconfigured":
      return message("refusedSite.internalUnconfigured", values);
    case "internal_unverified":
      return message("refusedSite.internalUnverified", values);
    case "key_over_plain_http":
      return message("refusedSite.plainHttpKey", values);
    default:
      return blockedAccess(row);
  }
}

/** The refused sites that the step's own fetches name, by call. */
const fetched = (step: StepView) =>
  Object.entries(step.tools).flatMap(([id, tool]) =>
    tool.failure?.code === "egress_denied" && tool.failure.target
      ? [{ id, of: site(step.runId, tool.failure.target) }]
      : [],
  );

/**
 * Puts the stored refusals in their runs' turns, oldest first. One site is said once: the fetch tool's own line or the line
 * that came live takes the reason, and only one that neither names gets a line of its own. One of no run stands at the
 * task's level; one of a run that this page doesn't show waits until it does. One look through the items, as this is made
 * again at each word of an answer.
 */
export function placeRefusedSites(
  state: Transcript,
  rows: readonly TaskEgressRefusal[],
): Transcript {
  const oldest = [...rows].sort(
    (a, b) => Date.parse(a.first_at) - Date.parse(b.first_at),
  );
  const outside = new Set<string>();
  const waiting = new Map<string, TaskEgressRefusal[]>();
  for (const row of oldest) {
    if (row.run_id === null) outside.add(site(null, row));
    else {
      const key = site(row.run_id, row);
      waiting.set(key, [...(waiting.get(key) ?? []), row]);
    }
  }
  const byFetch = new Set<string>();
  // The last item of each run: its own live lines come before what is added.
  const ends = new Map<string, number>();
  state.items.forEach((item, index) => {
    if (item.kind === "notice") {
      const run = item.refused?.runId;
      if (run && ends.has(run)) ends.set(run, index);
    } else if (item.runId) ends.set(item.runId, index);
    if (item.kind === "step")
      for (const { of } of fetched(item)) if (waiting.has(of)) byFetch.add(of);
  });
  // How many reasons of a site its live lines have taken.
  const taken = new Map<string, number>();
  const shown = state.items.map((item): Item | null => {
    if (item.kind === "step") {
      const mine = fetched(item).filter(({ of }) => byFetch.has(of));
      return mine.length > 0
        ? onFetches(item, mine, (of) => refusedSite(waiting.get(of)![0]!))
        : item;
    }
    if (item.kind !== "notice" || !item.refused) return item;
    const key = site(item.refused.runId, item.refused.target);
    if (outside.has(site(null, item.refused.target)) || byFetch.has(key))
      return null;
    const mine = waiting.get(key);
    if (!mine) return item;
    const number = taken.get(key) ?? 0;
    taken.set(key, number + 1);
    // The same told again a minute later adds nothing.
    return mine[number] ? { ...item, copy: refusedSite(mine[number]) } : null;
  });
  // What no line says yet, after the last of its run.
  const added = new Map<number, Item[]>();
  for (const [key, mine] of waiting) {
    const end = ends.get(mine[0]!.run_id!);
    if (end === undefined) continue;
    const said = byFetch.has(key) ? 1 : (taken.get(key) ?? 0);
    const lines = mine.slice(said).map((row): Item => ({
      kind: "notice",
      id: `refused-${row.id}`,
      copy: refusedSite(row),
    }));
    added.set(end, [...(added.get(end) ?? []), ...lines]);
  }
  const taskRefused = oldest
    .filter((row) => row.run_id === null)
    .map((row) => refusedSite(row));
  return {
    ...state,
    items: shown.flatMap((item, index) => [
      ...(item ? [item] : []),
      ...(added.get(index) ?? []),
    ]),
    ...(taskRefused.length > 0 ? { taskRefused } : {}),
  };
}

/** The step with their reasons on its refused fetches. */
function onFetches(
  step: StepView,
  mine: readonly { id: string; of: string }[],
  reasonOf: (key: string) => Copy,
): StepView {
  const tools = { ...step.tools };
  for (const { id, of } of mine)
    tools[id] = { ...tools[id]!, refused: reasonOf(of) };
  return { ...step, tools };
}
