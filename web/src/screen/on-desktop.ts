import { halted } from "../transcript/run-status";
import type { Transcript } from "../transcript/types";

/**
 * Whether a task's page offers its screen (ADR-0039 §5): its environment declares a desktop, and the person viewing is
 * the task's owner. Nobody else may see the screen (the gateway refuses them), so nobody else is offered its toggle,
 * its tab or its opening by itself (a UX review before 17.0).
 */
export function screenOffered(
  environment: { capabilities: readonly string[] } | undefined,
  task: { owner_id: string },
  me: string | null,
): boolean {
  return (
    (environment?.capabilities.includes("desktop") ?? false) &&
    me !== null &&
    task.owner_id === me
  );
}

/** Whether the agent has acted on the desktop: any `computer` call in the transcript. */
export function actedOnDesktop(transcript: Transcript): boolean {
  return transcript.items.some(
    (item) =>
      item.kind === "step" &&
      Object.values(item.tools).some((tool) => tool.name === "computer"),
  );
}

/**
 * Whether the agent is acting on the desktop right now: a `computer` call running (a UX review before 17.0), in an
 * environment that isn't gone for good (WEB-U-874).
 */
export function actingOnDesktop(transcript: Transcript): boolean {
  return (
    !halted(transcript) &&
    transcript.items.some(
      (item) =>
        item.kind === "step" &&
        Object.values(item.tools).some(
          (tool) => tool.name === "computer" && tool.status === "running",
        ),
    )
  );
}
