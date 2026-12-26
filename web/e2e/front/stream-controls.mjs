import { restartScreen } from "./screen.mjs";
import { askAgain, endStreams, restartStreams } from "./stream.mjs";

/**
 * Test controls for a task's open streams, only in this fake (never the web build). Whether the request was one.
 *
 * - `/__fake/restart`: the gateway restarting under a task's open page (WEB-U-234). With `gateway_link_ms`, it restarted
 *   under a step: the runtime then gives the lost model call back (a first-hour check).
 * - `/__fake/end-streams`: the streams end, with nothing said, and the task's run goes on (WEB-E2E-191).
 */
export function streamControls(url, request, response, sessions) {
  const restart = url.pathname === "/__fake/restart";
  if (!restart && url.pathname !== "/__fake/end-streams") return false;
  if (request.method !== "POST") return false;
  const id = url.searchParams.get("conversation");
  const linkMs = Number(url.searchParams.get("gateway_link_ms") ?? 0);
  for (const conversations of sessions.values()) {
    const conversation = conversations.get(id);
    if (!conversation) continue;
    if (!restart) {
      endStreams(conversation);
      continue;
    }
    restartStreams(conversation);
    if (linkMs > 0) askAgain(conversation, linkMs);
  }
  // A desktop task's screen restarts with the gateway: its Take over ends, as the new process records (ADR-0039).
  if (restart && id) restartScreen(id);
  response.statusCode = 204;
  response.end();
  return true;
}
