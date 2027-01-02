"use client";

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, useSyncExternalStore } from "react";

import { api } from "../api/client";
import { whileInSight } from "../api/in-sight";
import { serverClock } from "../api/server-clock";
import { openEventStream } from "../api/stream";

import { REPLAY_HOLD_MAX_MS, TranscriptStore } from "./store";

/**
 * Owns the native stream for one mounted conversation and exposes animation-frame snapshots. The task's record, as the
 * page last read it, lets the store catch up when the stream is held back (WEB-U-468).
 */
export function useTranscript(
  id: string,
  record?: { run_status?: string | undefined; last_activity_at: string },
) {
  const query = useQueryClient();
  const [store] = useState(
    () =>
      new TranscriptStore({
        open: openEventStream,
        schedule: (callback) => requestAnimationFrame(callback),
        cancel: (handle) => cancelAnimationFrame(handle),
        serverOffset: serverClock.offset,
        onClosed: () => {
          void query.invalidateQueries({ queryKey: ["session"] });
          void query.invalidateQueries({ queryKey: ["conversation", id] });
        },
        // What failed to load meanwhile, here and in the sidebar, is asked for again.
        onBack: () => {
          void query.refetchQueries({
            predicate: ({ state }) => state.status === "error",
          });
        },
        // As after a dropped line: notices that only a stream brings live are stored, and read from there.
        onAwake: () => {
          for (const key of ["conversation", "key-uses", "egress-refusals"])
            void query.invalidateQueries({ queryKey: [key, id] });
        },
        read: (after) => api.events(id, after),
        readRecord: () => api.conversation(id),
        // Only a page that knows whether its task ran holds the task's replay (WEB-U-580).
        ...(record ? { hold: REPLAY_HOLD_MAX_MS } : {}),
      }),
  );
  useEffect(() => {
    store.connect(id);
    const leave = whileInSight(
      () => store.rest(),
      () => store.wake(),
    );
    return () => {
      leave();
      store.dispose();
    };
  }, [store, id]);
  const status = record?.run_status;
  const at = record?.last_activity_at;
  useEffect(() => {
    if (at !== undefined) store.record(status, at);
  }, [store, status, at]);
  return useSyncExternalStore(
    store.subscribe,
    store.getSnapshot,
    store.getServerSnapshot,
  );
}
