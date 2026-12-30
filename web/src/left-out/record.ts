import type { QueryClient } from "@tanstack/react-query";

import type { Conversation, LeftOutPart } from "../protocol/generated/api";

/** What the task's record says is left out, as the page has it now. */
export const recorded = (cache: QueryClient, id: string) =>
  cache.getQueryData<Conversation>(["conversation", id])?.left_out ?? [];

/** Reads the record again: the gateway knows of a change that this page never heard of. */
export const readAgain = (cache: QueryClient, id: string) =>
  cache.invalidateQueries({ queryKey: ["conversation", id] });

/**
 * The gateway's answer goes into the task's record, which is what the page shows. The task's status may be another now, as
 * a left-out run gives none (GW-I-120): the record and the list are read again.
 */
export function keepLeftOut(
  cache: QueryClient,
  id: string,
  left_out: LeftOutPart[],
) {
  cache.setQueryData<Conversation>(
    ["conversation", id],
    (record) => record && { ...record, left_out },
  );
  void cache.invalidateQueries({ queryKey: ["conversation", id] });
  void cache.invalidateQueries({ queryKey: ["conversations"] });
}
