const stages = [
  { state: "queued", queue: { ahead: 2 } },
  { state: "queued", queue: { ahead: 1 } },
  { state: "queued", queue: { ahead: 0 } },
  { state: "creating" },
];

/** A task whose workspace another task holds (WEB-U-776). */
const workspaceStages = [
  { state: "queued", queue: { ahead: 0, reason: "workspace" } },
  { state: "creating" },
];
/** A microVM task whose environment's file system the gateway builds, after an upgrade say (WEB-E2E-394). */
const buildStages = [
  { state: "queued", queue: { ahead: 0, reason: "environment_build" } },
  { state: "creating" },
];
/**
 * As the gateway: the environment is up and has been given the message, and no run has taken it yet. No frame says that
 * it was handed over; the list does, when it is read (GW-I-652).
 */
const environmentStages = [
  { state: "creating" },
  { state: "ready", handed: true },
];
const plans = new Map([
  ["Wait for a free slot", stages],
  ["Wait for the workspace", workspaceStages],
  ["Wait for the environment", environmentStages],
  ["Wait for the build", buildStages],
  // Its environment fails once it has waited (stream.mjs, beginRun).
  ["Fail before starting, after a wait", stages],
]);

/** The fake scheduler advances only under test control; no wall-clock race changes the position. */
export function queueMessage(conversation, text) {
  if (!plans.has(text)) return false;
  conversation.admission = { stage: 0, text };
  conversation.running = true;
  return true;
}

/** Returns the current transient snapshot; it is never part of durable history. */
export function admissionStatus(conversation) {
  const current = conversation.admission;
  return current ? plans.get(current.text)[current.stage] : null;
}

/** Returns the unchanged accepted message only when admission completes. */
export function advanceQueue(conversation) {
  const current = conversation.admission;
  if (++current.stage < plans.get(current.text).length) return null;
  conversation.admission = null;
  return current.text;
}
