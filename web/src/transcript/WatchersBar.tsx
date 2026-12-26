import { useState } from "react";

import { api } from "../api/client";
import { useOutOfReach } from "../api/use-reach";
import { useT } from "../i18n/I18nProvider";
import type { Watcher } from "../protocol/generated/api";
import { Button } from "../ui/Button";
import { useNarrow } from "../ui/use-narrow";
import { WordHint } from "../ui/WordHint";

import "./watchers-catalogue";

type Stop = "idle" | "stopping" | "failed";

/**
 * The task's watchers (ADR-0042): what they watch, and Stop watchers. Absent while none runs. The status line holds
 * the count and the commands only; the button follows it outside, so it is met as a button, never read as the status.
 * On a phone all of it is one line: the count, whose tap shows the commands, and the button beside it (WEB-U-800).
 */
export function WatchersBar({
  conversationId,
  watchers,
}: {
  conversationId: string;
  watchers: readonly Watcher[];
}) {
  const t = useT();
  const running = watchers.map((watcher) => watcher.id).join(",");
  // A stop belongs to the list it was asked for: another list (one started or ended) means it has done its part, or a
  // new watcher can be stopped again.
  const [asked, setAsked] = useState<{ list: string; stop: Stop } | null>(null);
  const stop = asked?.list === running ? asked.stop : "idle";
  const setStop = (next: Stop) => setAsked({ list: running, stop: next });
  // A stop that failed because nothing of the page gets through: only a page load helps (WEB-U-729).
  const out = useOutOfReach() !== null && stop === "failed";
  const phone = useNarrow();
  if (watchers.length === 0) return null;
  const count = t("watchers.watching", { count: watchers.length });
  const commands = watchers.map((watcher) => watcher.command).join(", ");
  return (
    <div className="watchers-bar">
      <div role="status" aria-live="polite">
        {phone ? (
          <p className="type-small muted">
            <WordHint words={count} hint={commands} />
          </p>
        ) : (
          <p className="type-small muted watchers-line" title={commands}>
            {count}
            {" · "}
            <code className="type-code">{commands}</code>
          </p>
        )}
        {stop === "stopping" && (
          <p className="type-small muted">{t("watchers.stopping")}</p>
        )}
      </div>
      {stop === "failed" && (
        <p className="type-small" role="alert">
          {t(out ? "watchers.notStopped" : "watchers.stopFailed")}
        </p>
      )}
      {stop !== "stopping" && (
        <Button
          variant="ghost"
          className={out ? "reload-own" : ""}
          onClick={() => {
            if (out) {
              window.location.reload();
              return;
            }
            setStop("stopping");
            api
              .stopWatchers(conversationId)
              .execute()
              .catch(() => setStop("failed"));
          }}
        >
          {t(out ? "error.reloadPage" : "watchers.stop")}
        </Button>
      )}
    </div>
  );
}
