import type { QueryClient } from "@tanstack/react-query";

import type { Conversation } from "../protocol/generated/api";

/**
 * Keeps a changed task as the gateway answered it. `cannot_run` comes only with the task's own read, so the answer to a
 * change never says that it is over: what the page knew stays until that read (GW-I-461).
 */
export function keepAnswered(cache: QueryClient, task: Conversation): void {
  cache.setQueryData<Conversation>(["conversation", task.id], (known) =>
    known?.cannot_run ? { ...task, cannot_run: known.cannot_run } : task,
  );
}
