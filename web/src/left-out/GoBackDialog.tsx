import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";
import type { Watcher } from "../protocol/generated/api";
import type { Transcript } from "../transcript/types";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";

import "./catalogue";
import { putBack, unheard, waits } from "./box";
import type { GoBack, Point } from "./go-back";
import { listed } from "./just-read";
import { isPart, partAt, partMade, type Parts } from "./parts";
import { short } from "./points";
import { keepLeftOut, readAgain, recorded } from "./record";
import { isRefusal, isStale, refusal } from "./refusals";
import { filesChanged, leaveOut } from "./requests";
import { wouldLeaveOut } from "./stays";

/** So many answers are named; how many messages go stands above them. */
const NAMED = 10;

/**
 * The question before a part of the task is left out (ADR-0048, WEB-U-736): how many messages the agent forgets, that they
 * can come back, which answers go, what it forgets that it did, and what stays as it is. It asks for exactly what its person had seen as it opened: whatever has come
 * since is refused by the gateway, the question says so and counts anew.
 */
export function GoBackDialog({
  point,
  goBack,
  transcript,
  leftOut,
  watchers,
  desktop,
  onClose,
}: {
  point: Point;
  goBack: GoBack;
  transcript: Transcript;
  leftOut: Parts;
  /** Those that run. */
  watchers: readonly Watcher[];
  /** The task has a Desktop. */
  desktop: boolean;
  onClose: () => void;
}) {
  const t = useT();
  const cache = useQueryClient();
  const request = useRequest();
  const [seen, setSeen] = useState(goBack.seen);
  const { id } = goBack;
  const { from, before, further, own } = point;
  const files = useQuery({
    queryKey: ["files-changed", id, from, seen.last_seq],
    queryFn: ({ signal }) => filesChanged(id, from, signal),
    retry: false,
    gcTime: 0,
  }).data;
  // Another tab left this point out meanwhile, or this one did and hasn't heard the answer yet: there is nothing to ask any
  // more, once a press has its end.
  const gone = partAt(leftOut, from) !== null && !request.pending;
  useEffect(() => {
    if (gone) onClose();
  }, [gone, onClose]);
  const would = wouldLeaveOut(transcript, from, seen);
  const count = would.messages;
  const read = listed(point.read, t("leftOut.output"));
  // By the clock of the task's sandboxes, which stamps both.
  const { since } = would;
  const started = watchers.filter(
    ({ started_at }) =>
      since !== null && Date.parse(started_at) >= Date.parse(since),
  );
  const stays = [
    point.answers.length > 0 &&
      t("leftOut.answers", {
        names: [
          ...point.answers
            .slice(0, NAMED)
            .map((text) => t("leftOut.quoted", { text })),
          ...(point.answers.length > NAMED ? ["…"] : []),
        ].join(", "),
      }),
    own &&
      t(own.files.length > 0 ? "leftOut.filesReturn" : "leftOut.textReturns"),
    read !== "" && t("leftOut.notOpened", { names: read }),
    // Without a record of the files there is no number.
    files && t("leftOut.filesChanged", { count: files }),
    // Always: a command can have sent something too, and no list knows it.
    t("leftOut.files"),
    desktop && t("leftOut.desktop"),
    watchers.length > 0 && t("leftOut.watchers", { count: watchers.length }),
    started.length > 0 &&
      t("leftOut.watchersStarted", {
        names: started.map(({ command }) => short(command)).join(", "),
      }),
    would.connectors.length > 0 &&
      t("leftOut.connectors", { names: would.connectors.join(", ") }),
    would.helpers && t("leftOut.helpers"),
    would.sent && t("leftOut.sent"),
    would.notes.length > 0 &&
      t("leftOut.notes", { names: would.notes.join(", ") }),
  ].filter((line) => typeof line === "string");
  const go = async () => {
    const part = partMade(transcript, seen.left_out, from, seen.last_seq);
    const before = waits(id, part);
    const result = await request.run(() => leaveOut(id, from, seen));
    if (!result.ok) {
      const { error } = result;
      if (!error) return;
      if (isRefusal(error)) {
        // What has come since is on the page by now, or in the task's record: the next press is for that.
        setSeen(goBack.seen());
        if (!isStale(error)) return;
        await readAgain(cache, id);
        setSeen({ ...goBack.seen(), left_out: recorded(cache, id) });
        return;
      }
      // Nobody knows whether it was changed: it may be on the page already, else its fold does the rest as it comes.
      const out = partAt(recorded(cache, id), from);
      if (!out) unheard(id, { from, part, own, count });
      // Another change took the point out: this one was not made.
      if (!isPart(out, part)) return;
    }
    // An earlier press had made it, and its fold did the rest while this one was on its way (WEB-U-904).
    if (before && !waits(id, part)) {
      if (result.ok) keepLeftOut(cache, id, result.value);
      onClose();
      return;
    }
    putBack(id, from, own, goBack.box());
    if (result.ok) keepLeftOut(cache, id, result.value);
    goBack.done({ said: t("leftOut.saidOut", { count }), focus: "box" });
    onClose();
  };
  return (
    <Dialog
      open
      title={t(
        further
          ? "leftOut.furtherTitle"
          : before
            ? "leftOut.beforeTitle"
            : "leftOut.fromTitle",
      )}
      onClose={() => {
        if (!request.pending) onClose();
      }}
      actions={
        <>
          <Button
            variant="secondary"
            disabled={request.pending}
            onClick={onClose}
          >
            {t("common.cancel")}
          </Button>
          <Button
            variant="primary"
            loading={request.pending}
            onClick={() => void go()}
          >
            {t(before ? "leftOut.goBack" : "leftOut.continue")}
          </Button>
        </>
      }
    >
      <p>{t(before ? "leftOut.beforeText" : "leftOut.fromText", { count })}</p>
      <ul className="left-out-stays">
        {stays.map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
      {request.error && (
        <p role="alert" className="confirm-notice">
          {refusal(request.error, t)}
        </p>
      )}
    </Dialog>
  );
}
