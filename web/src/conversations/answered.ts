import type { QueryClient } from "@tanstack/react-query";

import type { Conversation } from "../protocol/generated/api";

/**
 * Keeps a changed task as the gateway answered it. `cannot_run` comes only with the task's own read, so the answer to a
 * change never says that it is over: what the page knew stays until that read (GW-I-461). So it is with what is left out of
 * the task (ADR-0048, WEB-U-886), unless the answer has a word of its own on it.
 */
export function keepAnswered(cache: QueryClient, task: Conversation): void {
  cache.setQueryData<Conversation>(["conversation", task.id], (known) =>
    known
      ? {
          ...(known.cannot_run && { cannot_run: known.cannot_run }),
          ...(known.left_out && { left_out: known.left_out }),
          ...task,
        }
      : task,
  );
}
