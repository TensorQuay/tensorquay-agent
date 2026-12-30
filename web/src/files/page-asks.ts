import { hashKey, type QueryKey } from "@tanstack/react-query";

import { ApiError } from "../api/error";
import type { SandboxState } from "../protocol/generated/protocol";

import { waitingForSlot } from "./file-errors";

/*
 * Who asks for a task's files (GW-I-660). On a microVM they are read through the task's sandbox, so a question can start one.
 * Only a person's may: one press lets the next read of its query start one. Every other read of the page's (a load, the
 * window's focus, a run's end, asking again after a failure) asks "only if it's awake" (GW-I-598, GW-I-660).
 */

/** A page's own question found the task's sandbox at rest: nothing failed, and a press reads it. The page's own code. */
const AT_REST = "at_rest";
export const isResting = (error: unknown) =>
  error instanceof ApiError && error.code === AT_REST;
/** At rest, also by the gateway's own code: only a person's press may wake it (GW-I-598). */
export const isAsleep = (error: unknown) =>
  isResting(error) ||
  (error instanceof ApiError && error.code === "sandbox_not_ready");

/** The states of a sandbox that answers for its files. */
const AWAKE: ReadonlySet<SandboxState> = new Set(["ready", "busy", "idle"]);
export const isAwake = (state: SandboxState) => AWAKE.has(state);

/** Whether the gateway has answered a question with `if_awake` in it: an address in a frame has no second try. */
let known = false;
export const takesTheWord = () => known;

/** A gateway from before 18.7.0 refuses `if_awake`, a word it doesn't know: it is asked again as it was then. */
export const refusesTheWord = (error: unknown) =>
  error instanceof ApiError &&
  error.status === 400 &&
  error.code !== "path_invalid";

/** How long a press waits for its read to begin; it begins at once, or after the pause a busy gateway asks for. */
const BEGINS_MS = 5_000;
const BUSY_MS = 15_000;
const pressed = new Map<string, number>();
/** The queries whose last answer was "at rest": one being asked again has no error to tell it by. */
const resting = new Set<string>();
export const wasResting = (key: QueryKey) => resting.has(hashKey(key));

/** Told when a person's read was answered: the task is awake, so what rested can be read. */
const woken = new Set<() => void>();
export function onWoken(tell: () => void) {
  woken.add(tell);
  return () => void woken.delete(tell);
}

/** A person asked for this query: its next read may start the task's sandbox. */
export function pressFor(key: QueryKey, within = BEGINS_MS) {
  pressed.set(hashKey(key), Date.now() + within);
}

/** Reads a query for whoever asked: `ask(true)` for the page itself, `ask(false)` for a person's press. */
export async function readFor<T>(
  key: QueryKey,
  signal: AbortSignal,
  ask: (ifAwake: boolean) => Promise<T>,
): Promise<T> {
  const hash = hashKey(key);
  const byPerson = () => (pressed.get(hash) ?? 0) > Date.now();
  if (!byPerson())
    try {
      const read = await ask(true);
      known = true;
      resting.delete(hash);
      return read;
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      const atRest = error.code === "sandbox_not_ready";
      const older = refusesTheWord(error);
      known = !older;
      // Pressed while the page's own question was on its way: the press is answered, not that question.
      if (!older && !(atRest && byPerson())) {
        if (!atRest) throw error;
        resting.add(hash);
        throw new ApiError(409, AT_REST, "");
      }
    }
  try {
    const read = await ask(false);
    pressed.delete(hash);
    resting.delete(hash);
    for (const tell of woken) tell();
    return read;
  } catch (error) {
    // Asked again while every place is taken, or overtaken by another read of the same query: still the person's.
    if (waitingForSlot(error)) pressFor(key, BUSY_MS);
    else if (signal.aborted) pressFor(key);
    else {
      pressed.delete(hash);
      resting.delete(hash);
    }
    throw error;
  }
}
