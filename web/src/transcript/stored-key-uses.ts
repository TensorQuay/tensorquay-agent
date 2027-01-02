import type { TaskKeyUse } from "../protocol/generated/api";

import type { KeyUseView, StepView, Transcript } from "./types";

/**
 * A row of the task's stored key uses (GET /api/v1/conversations/{id}/key-uses, ADR-0037): one key, address and
 * outcome in one run, with when its first and last calls were. `run_id` is null for a refusal made while no run was
 * going (a process left behind calling after its run ended).
 */
export type StoredKeyUse = TaskKeyUse;

/**
 * How far the runtime's clock, which stamps the steps, and the gateway's, which stamps the rows, may disagree: a row
 * goes on a step only when it lies this far inside it.
 */
export const KEY_USE_SKEW_MS = 2_000;

/**
 * The same use of a key: the same sender, address and outcome, and the same name or one left out. A name is judged when
 * it is sent: someone removed from a shared key mid-run gets its name in the run's live refusal but not in
 * the stored row, which is the same use.
 */
const same = (a: KeyUseView, b: KeyUseView) =>
  a.sender === b.sender &&
  (a.name === b.name || a.name === null || b.name === null) &&
  a.host === b.host &&
  a.port === b.port &&
  a.outcome === b.outcome;

/** A run's steps in their order, with what is needed to place its rows. */
interface RunSteps {
  steps: { item: StepView; index: number }[];
  /** When each step's first attempt started; NaN for a time that can't be read. */
  starts: number[];
  /** Whether no step starts before the one ahead of it, as in every run whose clock wasn't set back. */
  ascending: boolean;
  /** The uses that the run says, live or by a row placed before. */
  said: KeyUseView[];
}

/** The steps of the runs that `rows` name, in one walk through the task. */
function stepsOf(
  state: Transcript,
  rows: readonly StoredKeyUse[],
): Map<string, RunSteps> {
  const named = new Map<string, RunSteps>();
  for (const { run_id } of rows)
    if (run_id !== null && !named.has(run_id))
      named.set(run_id, { steps: [], starts: [], ascending: true, said: [] });
  state.items.forEach((item, index) => {
    if (item.kind === "step")
      named.get(item.runId)?.steps.push({ item, index });
  });
  for (const [runId, run] of named) {
    run.steps.sort((a, b) => a.item.step - b.item.step);
    let before = -Infinity;
    for (const { item } of run.steps) {
      const start = Date.parse(item.firstStartedAt ?? item.startedAt ?? "");
      run.starts.push(start);
      // False for a time that can't be read too.
      if (!(start >= before)) run.ascending = false;
      before = start;
      if (item.keys) run.said.push(...item.keys);
    }
    run.said.push(...(state.runs[runId]?.keys ?? []));
  }
  return named;
}

/**
 * A page opened later reads the task's key uses (ADR-0037): each row goes on the step it lies clearly inside, else once
 * at its run's level (never on a guessed step); a refusal made while no run was going, once at the task's level. A use
 * already said, live or by another row, isn't said again; a row of a run this page doesn't show is left out. It is made
 * again at each word of an answer, so the task is walked through once, however many rows there are (WEB-U-911), and what
 * no row changes stays the same object.
 */
export function placeKeyUses(
  state: Transcript,
  rows: readonly StoredKeyUse[],
  marginMs = KEY_USE_SKEW_MS,
): Transcript {
  // The gateway lists the newest first; a step's lines read in the order they happened.
  const oldest = [...rows].sort(
    (a, b) => Date.parse(a.first_at) - Date.parse(b.first_at),
  );
  const named = stepsOf(state, rows);
  const onItems = new Map<number, { item: StepView; keys: KeyUseView[] }>();
  let runs = state.runs;
  let taskKeys = state.taskKeys ?? [];
  for (const row of oldest) {
    const use: KeyUseView = {
      sender: row.sender_id,
      name: row.name,
      host: row.host,
      port: row.port,
      outcome: row.outcome,
    };
    if (row.run_id === null) {
      if (!taskKeys.some((seen) => same(seen, use)))
        taskKeys = [...taskKeys, use];
      continue;
    }
    const runId = row.run_id;
    const run = runs[runId];
    const of = named.get(runId)!;
    if (!run && of.steps.length === 0) continue;
    if (of.said.some((seen) => same(seen, use))) continue;
    const on = stepOf(of, run?.finishedAt ?? null, row, marginMs);
    const target = on === null ? undefined : of.steps[on];
    if (target) {
      const placed = onItems.get(target.index);
      if (placed) placed.keys.push(use);
      else
        onItems.set(target.index, {
          item: target.item,
          keys: [...(target.item.keys ?? []), use],
        });
    } else if (run)
      runs = { ...runs, [runId]: { ...run, keys: [...(run.keys ?? []), use] } };
    else continue;
    of.said.push(use);
  }
  let items = state.items;
  if (onItems.size > 0) {
    items = [...items];
    for (const [index, { item, keys }] of onItems)
      items[index] = { ...item, keys };
  }
  return taskKeys.length > 0 || items !== state.items || runs !== state.runs
    ? { ...state, items, runs, ...(taskKeys.length > 0 ? { taskKeys } : {}) }
    : state;
}

/**
 * The step whose window holds all of a row's calls: from its first attempt's start to the next step's, each narrowed
 * by the margin, the last one's to the run's end widened by it (open while the run goes on). A run of one step takes
 * its every row; a time that can't be read places nothing.
 */
function stepOf(
  { starts, ascending }: RunSteps,
  finishedAt: string | null,
  row: StoredKeyUse,
  marginMs: number,
): number | null {
  if (starts.length === 1) return 0;
  const first = Date.parse(row.first_at);
  const last = Date.parse(row.last_at);
  const end = finishedAt === null ? Infinity : Date.parse(finishedAt);
  /** Whether the step at `k` ends clearly after the row's last call. */
  const endsAfter = (k: number) => {
    const next = starts[k + 1];
    return last <= (next === undefined ? end + marginMs : next - marginMs);
  };
  const holds = (k: number) => starts[k]! + marginMs <= first && endsAfter(k);
  if (!ascending) {
    const index = starts.findIndex((_, k) => holds(k));
    return index === -1 ? null : index;
  }
  // Only the first step that ends late enough can hold the row: each later one starts later still.
  let low = 0;
  let high = starts.length - 1;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (endsAfter(middle)) high = middle;
    else low = middle + 1;
  }
  return starts.length > 0 && holds(low) ? low : null;
}
