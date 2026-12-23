import type { Translate } from "../i18n/translate";
import type { Transcript } from "../transcript/types";

import type { RunChoice } from "./ChangesView";

/** The task's runs in order for the Changes tab, each by what began it: its message's first line, or whose wake it was. */
export function runChoices(transcript: Transcript, t: Translate): RunChoice[] {
  return transcript.items.flatMap((item) =>
    item.kind === "user" && item.runId
      ? [
          {
            id: item.runId,
            label: item.wake
              ? t("notice.wakeTeam")
              : item.channelWake
                ? t("notice.wakeChannel")
                : item.origin?.kind === "watcher"
                  ? t("prompt.watcher", { watcher: item.origin.watcher })
                  : item.origin?.kind === "task"
                    ? t("prompt.fromTask", { title: item.origin.title })
                    : (item.text.split("\n")[0] ?? ""),
            startedAt: transcript.runs[item.runId]?.startedAt ?? null,
          },
        ]
      : [],
  );
}
