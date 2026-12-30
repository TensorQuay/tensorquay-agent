import { formats } from "./formats";
import type { Schemas } from "./generated/api";
import type {
  ScreenEnded,
  ScreenEndedWhy,
  ServerFrame,
} from "./generated/protocol";
import {
  api,
  eventKinds,
  frameKinds,
  problemKinds,
  ServerFrame as validFrame,
} from "./generated/validators.core";

/**
 * The page's validators are precompiled from the generated schemas (scripts/validators.mjs), so the page ships no
 * schema compiler and runs no generated code at run time (a Content-Security-Policy without 'unsafe-eval' holds).
 * The core module every page loads checks the stream's frames and the API answers decoded outside an area; an area's
 * module (channels, settings, admin) registers its own when a file that decodes them imports it.
 */
type Validate = (value: unknown) => boolean;
const API_SCHEMA = "urn:tqa:api";
const registry = new Map<string, Map<string, Validate>>([
  [API_SCHEMA, new Map(Object.entries(api))],
]);

/** Adds an area's validators for schema `id` (called by the generated area modules). */
export function registerValidators(
  id: string,
  validators: Readonly<Record<string, Validate>>,
) {
  const known = registry.get(id) ?? new Map<string, Validate>();
  for (const [name, validate] of Object.entries(validators))
    known.set(name, validate);
  registry.set(id, known);
}

/** Whether the validators know a schema format; an unknown one would refuse every answer that uses it. */
export function knownFormat(name: string): boolean {
  return name in formats;
}

/** A frame or event kind this web does not know: kept only for its sequence, rendered as nothing. */
export type IgnoredFrame = { type: "ignored"; seq?: number };
export type ParsedFrame = ServerFrame | IgnoredFrame;

const FRAME_KINDS: ReadonlySet<string> = new Set(frameKinds);
const EVENT_KINDS: ReadonlySet<string> = new Set(eventKinds);
const PROBLEM_KINDS: ReadonlySet<string> = new Set(problemKinds);

export const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const validSeq = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;

/**
 * ARCHITECTURE §15: a frame kind, or an event kind inside a well-formed event frame, that this web does not know is
 * accepted as an opaque marker so the stream keeps its order; anything of a known kind that fails validation is
 * still an error.
 */
function unknownKind(value: unknown): IgnoredFrame | null {
  if (!record(value) || typeof value.type !== "string") return null;
  if (!FRAME_KINDS.has(value.type)) {
    if (!("seq" in value)) return { type: "ignored" };
    return validSeq(value.seq) ? { type: "ignored", seq: value.seq } : null;
  }
  if (value.type !== "event") return null;
  const event = value.event;
  if (!record(event) || typeof event.type !== "string") return null;
  if (EVENT_KINDS.has(event.type)) return null;
  if (!validSeq(value.seq) || typeof value.ts !== "string") return null;
  return { type: "ignored", seq: value.seq };
}

/** A failure code as the protocol writes them: a bare token. */
const CODE_TOKEN = /^[a-z0-9_]{1,64}$/;

/**
 * A known frame whose only fault is a failure code newer than this web (TOOL-U-036's tolerant decode): an event's or
 * an error frame's `code` that the generated enum doesn't list. It is checked with a code the enum does list in its
 * place, so every other field is still validated, and kept with its own code, which the page words as "The run
 * stopped" with the code after it. Without this a newer runtime's run.failed was dropped and the page never left
 * "Working…".
 */
function newerCode(value: unknown): boolean {
  if (!record(value)) return false;
  const holder =
    value.type === "event" && record(value.event) ? value.event : value;
  if (typeof holder.code !== "string" || !CODE_TOKEN.test(holder.code))
    return false;
  const known = structuredClone(value);
  const target =
    known.type === "event" && record(known.event) ? known.event : known;
  target.code = "internal";
  return validFrame(known);
}

/**
 * A retry whose only fault is a problem kind newer than this web (WEB-U-417; the runtime reads an unknown kind as
 * `other`, PROTO-U-044): checked, and kept, with the problem as `other`, so every other field is still validated. Without
 * this a tab still running the old app after an upgrade threw "Invalid protocol event" on the retry.
 */
function newerProblem(value: unknown): ServerFrame | null {
  if (!record(value) || value.type !== "event" || !record(value.event))
    return null;
  const problem = value.event.fallback_problem;
  if (
    value.event.type !== "provider.retry" ||
    !record(problem) ||
    typeof problem.kind !== "string" ||
    !CODE_TOKEN.test(problem.kind) ||
    PROBLEM_KINDS.has(problem.kind)
  )
    return null;
  const known = structuredClone(value);
  (known.event as Record<string, unknown>).fallback_problem = { kind: "other" };
  return validFrame(known) ? (known as ServerFrame) : null;
}

/** Every hand-back cause and why this page knows: a `Record`, so a value the protocol adds fails to compile until here. */
const ENDED: Readonly<Record<ScreenEnded, true>> = {
  hand_back: true,
  socket_closed: true,
  page_closed: true,
  sandbox_ended: true,
  access_changed: true,
  bridge_lost: true,
  restart: true,
};
const WHY: Readonly<Record<ScreenEndedWhy, true>> = {
  lost: true,
  environment_changed: true,
  other: true,
};
const newerToken = (value: unknown, known: object): boolean =>
  typeof value === "string" &&
  CODE_TOKEN.test(value) &&
  !Object.hasOwn(known, value);

/**
 * A screen notice whose `ended` or `why` is newer than this page (ADR-0039 §6, amended 19 Dec 2026; WEB-U-682): `checked`
 * has known values in their place, so every other field is still validated, and `kept` reads as a neutral end (`ended`
 * as `newer`, the why dropped). Null when both are known, or absent, or not a cause at all. Without this a page left
 * open across an upgrade refused the stream when a Take over ended.
 */
export function newerCause(
  notice: Record<string, unknown>,
): { checked: Record<string, unknown>; kept: Record<string, unknown> } | null {
  const ended = newerToken(notice.ended, ENDED);
  const why = newerToken(notice.why, WHY);
  if (!ended && !why) return null;
  const checked = { ...notice };
  const kept = { ...notice };
  delete checked.why;
  delete kept.why;
  if (ended) {
    checked.ended = "hand_back";
    kept.ended = "newer";
  }
  return { checked, kept };
}

/** A live screen notice with a newer cause, checked and kept as a neutral end; null for any other frame. */
function newerNotice(value: unknown): ServerFrame | null {
  if (!record(value) || value.type !== "screen.notice") return null;
  const newer = newerCause(value);
  return newer && validFrame(newer.checked)
    ? (newer.kept as ServerFrame)
    : null;
}

/** Words that only add to what a frame says; a later version may have more of each. */
const EXTRA_WORDS = ["failure", "provider_code", "cause"] as const;

/**
 * A known frame whose only fault is such a word newer than this page (WEB-U-813): it is read without the word, so nothing
 * unchecked is used, and with the ones this page does know. Without this a page left open over an upgrade lost its stream
 * at the first of them. Null when it holds none, or when anything else is wrong too.
 */
function withoutNewerWords(value: unknown): ServerFrame | null {
  if (!record(value)) return null;
  const valid = (frame: unknown) => validFrame(frame) || newerCode(frame);
  const bare = structuredClone(value);
  const holder =
    bare.type === "event" && record(bare.event) ? bare.event : bare;
  const words = EXTRA_WORDS.flatMap((name) => {
    const word = holder[name];
    if (typeof word !== "string") return [];
    delete holder[name];
    return [{ name, word }];
  });
  if (words.length === 0 || !valid(bare)) return null;
  for (const { name, word } of words) {
    holder[name] = word;
    if (!valid(bare)) delete holder[name];
  }
  return bare as ServerFrame;
}

/**
 * A watcher's end with a reason newer than this page (WEB-U-813): checked with one it knows, and kept without any, so the
 * page says only that the watcher ended. Null for any other frame, and when anything else is wrong.
 */
function newerEnd(value: unknown): ServerFrame | null {
  const known = structuredClone(value);
  if (!record(known) || !record(known.event)) return null;
  const { event } = known;
  if (event.type !== "watcher.ended" || typeof event.reason !== "string")
    return null;
  event.reason = "exited";
  if (!validFrame(known)) return null;
  delete event.reason;
  return known as ServerFrame;
}

/** Validates untrusted stream input before it reaches the reducer or a component. */
export function parseFrame(source: string): ParsedFrame {
  if (
    source.length > 262144 ||
    new TextEncoder().encode(source).length > 262144
  )
    // copy-lint: not user copy (internal diagnostic)
    throw new Error("Invalid event size");
  const value: unknown = JSON.parse(source);
  if (validFrame(value) || newerCode(value)) return value as ServerFrame;
  const newer =
    newerProblem(value) ??
    newerNotice(value) ??
    withoutNewerWords(value) ??
    newerEnd(value);
  if (newer) return newer;
  const ignored = unknownKind(value);
  // copy-lint: not user copy (internal diagnostic)
  if (!ignored) throw new Error("Invalid protocol event");
  return ignored;
}

/** Validates an API answer against one definition of the registered schema `id`. */
export function parseApiIn<Name extends keyof Schemas>(
  id: string,
  value: unknown,
  name: Name,
): Schemas[Name] {
  const validate = registry.get(id)?.get(name);
  if (!validate)
    // copy-lint: not user copy (internal diagnostic): a decoding file must import its area's validators
    throw new Error(`No validator for ${id} ${name}`);
  if (!validate(value))
    // copy-lint: not user copy (internal diagnostic)
    throw new Error(`Invalid API response: ${name} (${id})`);
  return value as Schemas[Name];
}

export function parseApi<Name extends keyof Schemas>(
  value: unknown,
  name: Name,
): Schemas[Name] {
  return parseApiIn(API_SCHEMA, value, name);
}
