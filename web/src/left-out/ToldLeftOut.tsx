import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import type { Conversation } from "../protocol/generated/api";

import type { Parts } from "./parts";

/**
 * Another tab went back in the task, or brought a part back. The record shows it at once and is read again with the task
 * list, as the task's status may be another now (GW-I-120); a read under way may have begun before the change. It comes with
 * the turns, off a task page's first scripts (WEB-U-014): a task without one has nothing to leave out.
 */
export function ToldLeftOut({ id, told }: { id: string; told: Parts }) {
  const cache = useQueryClient();
  useEffect(() => {
    const queryKey = ["conversation", id];
    cache.setQueryData<Conversation>(
      queryKey,
      (record) => record && { ...record, left_out: [...told] },
    );
    void cache.invalidateQueries({ queryKey });
    void cache.invalidateQueries({ queryKey: ["conversations"] });
  }, [told, cache, id]);
  return null;
}
