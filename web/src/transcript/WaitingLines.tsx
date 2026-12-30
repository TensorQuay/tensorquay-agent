"use client";

import { useQueryClient } from "@tanstack/react-query";
import { useId } from "react";

import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";

import { requestFailureMessage } from "./action-failure";
import type { HeldMessages } from "./Composer";
import { discardLines, sendLines } from "./lines-requests";
import "./waiting-catalogue";
import { firstWords, RowAction } from "./waiting-row";

/**
 * What the task's watchers printed that waits behind a refused run (ADR-0048 section 14, WEB-U-808), in one row whichever
 * watcher it was: how much, why, the newest one's words, and for the task's own person Send them
 * now and Cancel. Cancel throws away only what was shown: a line that came since stays.
 */
export function WaitingLines({
  lines: { task, count, items, watching, mine },
  onGone,
}: {
  lines: NonNullable<HeldMessages["lines"]>;
  /** The row had the focus and is gone: the message box takes it (WEB-U-586). */
  onGone: () => void;
}) {
  const t = useT();
  const cache = useQueryClient();
  const request = useRequest();
  const lineId = useId();
  const newest = items.at(-1);
  if (!newest) return null;
  const press = (ask: () => Promise<void>) => async () => {
    if ((await request.run(ask)).ok)
      void cache.invalidateQueries({ queryKey: ["held", task] });
  };
  const said = [
    t("composer.linesWait", { count }),
    !watching && t("composer.linesNobody"),
  ].filter(Boolean);
  const words = firstWords([newest], t);
  return (
    <li className="type-small composer-queued">
      <span className="composer-queued-line" id={lineId}>
        {/* The reason is read whole, where another row's lead may be cut. */}
        <span className="muted">{said.join(" ")}</span>
        {words && (
          <>
            {" "}
            <bdi className="composer-queued-text">{words}</bdi>
          </>
        )}
        {request.error && (
          <span role="alert"> {requestFailureMessage(request.error, t)}</span>
        )}
      </span>
      {mine && (
        <div className="composer-queued-actions">
          <RowAction
            describedBy={lineId}
            onGone={onGone}
            onClick={() => void press(() => sendLines(task))()}
          >
            {t("composer.linesSend")}
          </RowAction>
          <RowAction
            describedBy={lineId}
            onGone={onGone}
            onClick={() => void press(() => discardLines(task, newest.id))()}
          >
            {t("composer.cancelReports", { count })}
          </RowAction>
        </div>
      )}
    </li>
  );
}
