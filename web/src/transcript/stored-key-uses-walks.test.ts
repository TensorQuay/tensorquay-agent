import { describe, expect, it } from "vitest";

import { emptyTranscript } from "./reducer";
import {
  KEY_USE_SKEW_MS,
  placeKeyUses,
  type StoredKeyUse,
} from "./stored-key-uses";
import type { KeyUseView, StepView, Transcript } from "./types";

const START = Date.UTC(2026, 0, 1);
const at = (seconds: number) => new Date(START + seconds * 1000).toISOString();

/** The same numbers at every run, so a red case can be played again. */
function numbers(seed: number) {
  let state = seed;
  const next = () => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
    return state / 2_147_483_648;
  };
  return {
    chance: (share: number) => next() < share,
    up: (to: number) => Math.floor(next() * to),
    of: <T>(values: readonly T[]): T =>
      values[Math.floor(next() * values.length)]!,
  };
}
type Numbers = ReturnType<typeof numbers>;

const RUNS = ["run-0", "run-1", "run-2", "run-3"];
const HOSTS = ["a.example", "b.example", "c.example"];
const aUse = (pick: Numbers): KeyUseView => ({
  sender: pick.of(["me", "other"]),
  name: pick.of(["WORK", "HOME", null]),
  host: pick.of(HOSTS),
  port: pick.of([443, 8443]),
  outcome: pick.of(["ok", "expired"]),
});

/** A task as no person would make it: steps out of order, twice or without a time, runs without a record. */
function aTask(pick: Numbers): Transcript {
  const orderly = pick.chance(0.5);
  let clock = 0;
  const items = Array.from({ length: pick.up(24) }, (_, index) => {
    if (pick.chance(0.15))
      return { kind: "notice", id: `notice-${index}`, copy: { key: "x" } };
    clock += pick.up(12);
    const start = orderly ? at(clock) : at(pick.up(120));
    const run = orderly ? RUNS[Math.floor(index / 8)]! : pick.of(RUNS);
    return {
      kind: "step",
      id: `step-${index}`,
      runId: run,
      step: orderly ? index : pick.up(10),
      startedAt: pick.chance(0.1) ? null : start,
      ...(pick.chance(0.5)
        ? { firstStartedAt: pick.chance(0.1) ? "never" : start }
        : {}),
      ...(pick.chance(0.1) ? { keys: [aUse(pick)] } : {}),
    };
  });
  const runs = Object.fromEntries(
    RUNS.filter(() => pick.chance(0.8)).map((id) => [
      id,
      {
        finishedAt: pick.of([null, "never", at(pick.up(160))]),
        ...(pick.chance(0.1) ? { keys: [aUse(pick)] } : {}),
      },
    ]),
  );
  return {
    ...emptyTranscript(),
    items,
    runs,
    ...(pick.chance(0.2) ? { taskKeys: [aUse(pick)] } : {}),
  } as unknown as Transcript;
}

const someRows = (pick: Numbers): StoredKeyUse[] =>
  Array.from({ length: pick.up(14) }, (_, index) => {
    const from = pick.up(150);
    const { sender, ...use } = aUse(pick);
    return {
      ...use,
      id: `use-${index}`,
      sender_id: sender,
      run_id: pick.chance(0.1) ? null : pick.of([...RUNS, "run-elsewhere"]),
      count: 1,
      first_at: at(from),
      last_at: at(from + (pick.chance(0.6) ? 0 : pick.up(9))),
    } as StoredKeyUse;
  });

/** One row at a time, each through the whole task: the way it was until 18.7.0, word for word, to compare with. */
function rowByRow(
  state: Transcript,
  rows: readonly StoredKeyUse[],
  marginMs = KEY_USE_SKEW_MS,
): Transcript {
  const same = (a: KeyUseView, b: KeyUseView) =>
    a.sender === b.sender &&
    (a.name === b.name || a.name === null || b.name === null) &&
    a.host === b.host &&
    a.port === b.port &&
    a.outcome === b.outcome;
  const stepOf = (
    steps: readonly StepView[],
    finishedAt: string | null,
    row: StoredKeyUse,
  ): number | null => {
    if (steps.length === 1) return 0;
    const first = Date.parse(row.first_at);
    const last = Date.parse(row.last_at);
    const starts = steps.map((step) =>
      Date.parse(step.firstStartedAt ?? step.startedAt ?? ""),
    );
    const end = finishedAt === null ? Infinity : Date.parse(finishedAt);
    const index = starts.findIndex((start, k) => {
      const next = starts[k + 1];
      const until = next === undefined ? end + marginMs : next - marginMs;
      return start + marginMs <= first && last <= until;
    });
    return index === -1 ? null : index;
  };
  const oldest = [...rows].sort(
    (a, b) => Date.parse(a.first_at) - Date.parse(b.first_at),
  );
  let items = state.items;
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
    const steps = items
      .flatMap((item, index) =>
        item.kind === "step" && item.runId === runId ? [{ item, index }] : [],
      )
      .sort((a, b) => a.item.step - b.item.step);
    if (!run && steps.length === 0) continue;
    const said = [
      ...steps.flatMap(({ item }) => item.keys ?? []),
      ...(run?.keys ?? []),
    ];
    if (said.some((seen) => same(seen, use))) continue;
    const on = stepOf(
      steps.map(({ item }) => item),
      run?.finishedAt ?? null,
      row,
    );
    const target = on === null ? undefined : steps[on];
    if (target) {
      items = [...items];
      items[target.index] = {
        ...target.item,
        keys: [...(target.item.keys ?? []), use],
      };
    } else if (run)
      runs = { ...runs, [runId]: { ...run, keys: [...(run.keys ?? []), use] } };
  }
  return taskKeys.length > 0 || items !== state.items || runs !== state.runs
    ? { ...state, items, runs, ...(taskKeys.length > 0 ? { taskKeys } : {}) }
    : state;
}

/** A task's one long run of `length` steps, 10 s each. */
function long(length: number): Transcript {
  const items = Array.from({ length }, (_, index) => ({
    kind: "step",
    id: `step-${index}`,
    runId: "run-0",
    step: index,
    startedAt: at(index * 10),
  }));
  return {
    ...emptyTranscript(),
    items,
    runs: { "run-0": { finishedAt: null } },
  } as unknown as Transcript;
}
/** `count` uses of different sites, spread over the run, each clearly inside a step. */
const spread = (count: number, length: number): StoredKeyUse[] =>
  Array.from({ length: count }, (_, index) => {
    const when = at(Math.floor((index * length) / count) * 10 + 5);
    return {
      id: `use-${index}`,
      run_id: "run-0",
      sender_id: "me",
      name: "WORK",
      host: `s${index}.example`,
      port: 443,
      outcome: "ok",
      count: 1,
      first_at: when,
      last_at: when,
    };
  });

/** How often `work` goes through a list of at least `length` entries, a copy included, whichever way it does. */
function walks(length: number, work: () => void): number {
  const ways = [
    Symbol.iterator,
    ...(["map", "flatMap", "filter", "forEach", "reduce", "slice"] as const),
    ...(["concat", "sort", "toSorted", "with", "some", "every"] as const),
    ...(["find", "findIndex", "findLast", "findLastIndex"] as const),
    ...(["entries", "keys", "values"] as const),
  ];
  let count = 0;
  const before = ways.map((way) => ({
    way,
    own: Reflect.get(Array.prototype, way) as () => unknown,
  }));
  const put = (way: (typeof ways)[number], value: unknown) => {
    Object.defineProperty(Array.prototype, way, {
      value,
      configurable: true,
      writable: true,
      enumerable: false,
    });
  };
  try {
    for (const { way, own } of before)
      put(way, function (this: unknown[], ...given: unknown[]): unknown {
        if (this.length >= length) count += 1;
        return Reflect.apply(own, this, given) as unknown;
      });
    work();
  } finally {
    for (const { way, own } of before) put(way, own);
  }
  return count;
}

/** The step's own reads of what it is, so that a walk by index is counted too. */
function looks(state: Transcript, work: (state: Transcript) => void): number {
  let count = 0;
  const items = state.items.map((item) => {
    const { kind, ...rest } = item;
    return Object.defineProperty(rest, "kind", {
      enumerable: true,
      get: (): unknown => {
        count += 1;
        return kind;
      },
    });
  });
  work({ ...state, items } as unknown as Transcript);
  return count;
}

// 30 Dec 2026: each stored use went through the whole task by itself, again at each word of an answer. A run of 10,000
// steps with 100 uses took 128 ms a word.
describe("WEB-U-911 many stored key uses are placed in one go", () => {
  it("gives what one by one gave, in the same order, and keeps every object that it doesn't change", () => {
    const seen = { steps: 0, runs: 0, task: 0, nothing: 0 };
    for (let seed = 1; seed <= 3_000; seed++) {
      const pick = numbers(seed);
      const state = aTask(pick);
      const rows = someRows(pick);
      const was = rowByRow(state, rows);
      const is = placeKeyUses(state, rows);
      const told = `seed ${seed}`;
      expect(JSON.stringify(is), told).toBe(JSON.stringify(was));
      const kept = (after: Transcript) => ({
        whole: after === state,
        items: after.items === state.items,
        each: after.items.map((item, index) => item === state.items[index]),
        runs: after.runs === state.runs,
        run: RUNS.map((id) => after.runs[id] === state.runs[id]),
      });
      expect(kept(is), told).toEqual(kept(was));
      if (was === state) seen.nothing += 1;
      if (was.items !== state.items) seen.steps += 1;
      if (was.runs !== state.runs) seen.runs += 1;
      if (was.taskKeys !== state.taskKeys) seen.task += 1;
    }
    // The tasks above reach every way a use can go; else the comparison says little.
    for (const count of Object.values(seen)) expect(count).toBeGreaterThan(100);
  });

  it("goes through a long task as often for a hundred uses as for one", () => {
    const length = 2_000;
    const state = long(length);
    const cost = (count: number) => {
      const rows = spread(count, length);
      return {
        walks: walks(length, () => placeKeyUses(state, rows)),
        looks: looks(state, (looked) => placeKeyUses(looked, rows)) / length,
      };
    };
    const [one, hundred] = [cost(1), cost(100)];
    expect(
      placeKeyUses(state, spread(100, length)).items.filter(
        (item) => item.kind === "step" && item.keys?.length === 1,
      ),
    ).toHaveLength(100);
    expect(one.walks).toBeGreaterThan(0);
    expect(hundred.walks).toBe(one.walks);
    // A changed step is copied, which reads it once more.
    expect(hundred.looks).toBeLessThanOrEqual(one.looks + 100 / length);
  });
});
