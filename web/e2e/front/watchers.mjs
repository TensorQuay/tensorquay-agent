import { frame } from "./fixtures.mjs";
import { emit, notify } from "./stream.mjs";

const json = (response, status, value) => {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(value));
};

/** A task's watchers (ADR-0042): the list, Stop watchers, and a sandbox lost with them; true when it answered. */
export function watcherRoute(conversation, suffix, method, response) {
  // ADR-0042: the watchers running in the task's sandbox, oldest first.
  if (suffix === "/watchers" && method === "GET") {
    json(response, 200, { watchers: conversation.watchers ?? [] });
    return true;
  }
  // One begins in the middle of a run: its notice waits for the run's end, and watchers.now says it at once (WEB-E2E-277).
  if (suffix === "/_fixture/watcher-now" && method === "POST") {
    conversation.watchers = [
      {
        id: "w1",
        command: "python3 watch_chat.py",
        started_at: new Date().toISOString(),
      },
    ];
    notify(conversation, {
      type: "watchers.now",
      watchers: conversation.watchers,
    });
    response.writeHead(204).end();
    return true;
  }
  // Stop watchers: accepted with no body, and each watcher's end comes as its notice, outside any run (WEB-E2E-189).
  if (suffix === "/watchers/stop" && method === "POST") {
    const stopped = conversation.watchers ?? [];
    conversation.watchers = [];
    response.writeHead(202).end();
    if (conversation.running) {
      notify(conversation, { type: "watchers.now", watchers: [] });
      return true;
    }
    for (const { id } of stopped)
      emit(conversation, {
        ...frame(conversation.history.length + 1, {
          type: "watcher.ended",
          watcher: id,
          reason: "stopped_by_person",
        }),
        run_id: null,
      });
    return true;
  }
  // A sandbox lost while the server was away: no watcher's notice, only the watcher's own message (WEB-E2E-240).
  if (suffix === "/_fixture/watcher-lost" && method === "POST") {
    conversation.watchers = [];
    const event = {
      type: "message.user",
      text: "Ended: its sandbox is gone.",
      attachments: [],
      origin: { kind: "watcher", watcher: "w1" },
    };
    emit(conversation, {
      ...frame(conversation.history.length + 1, event),
      run_id: null,
    });
    response.writeHead(204).end();
    return true;
  }
  return false;
}
