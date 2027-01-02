import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import type { LeftOutPart } from "../protocol/generated/protocol";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";

import "./catalogue";
import { takeOut, unheardBack } from "./box";
import type { GoBack } from "./go-back";
import { keepLeftOut, readAgain } from "./record";
import { isRefusal, isStale, refusal } from "./refusals";
import { bringBack } from "./requests";

const WHY: Readonly<Record<NonNullable<GoBack["why"]>, MessageKey>> = {
  working: "leftOut.errWorking",
  waiting: "leftOut.errWaiting",
  unanswered: "leftOut.errUnanswered",
  helper: "leftOut.errHelper",
};

/**
 * Brings a left-out part back to its place, or everything (`part` null), when what was left out can't be read any more
 * (WEB-U-756). A part with a refused message asks first, since the next message may be refused again.
 */
export function BringBack({
  part,
  messages = 0,
  refused = false,
  goBack,
}: {
  part: LeftOutPart | null;
  messages?: number;
  refused?: boolean;
  goBack: GoBack;
}) {
  const t = useT();
  const cache = useQueryClient();
  const request = useRequest();
  const [asking, setAsking] = useState(false);
  const [blocked, setBlocked] = useState<MessageKey | null>(null);
  const { id, why } = goBack;
  const from = part?.from ?? null;
  const go = async () => {
    const result = await request.run(() => bringBack(id, from, goBack.seen()));
    setAsking(false);
    if (!result.ok) {
      const { error } = result;
      if (error && isStale(error)) void readAgain(cache, id);
      // Nobody knows whether it was changed: should it have been, the box follows as the list says so (WEB-U-904).
      else if (error && !isRefusal(error)) unheardBack(id, part);
      return;
    }
    takeOut(id, part, goBack.box());
    keepLeftOut(cache, id, result.value);
    goBack.done(
      from === null
        ? { said: t("leftOut.saidAllBack"), focus: "box" }
        : { said: t("leftOut.saidBack", { count: messages }), focus: from },
    );
  };
  const press = () => {
    setBlocked(why && WHY[why]);
    if (why) return;
    if (refused) setAsking(true);
    else void go();
  };
  const problem = request.error
    ? refusal(request.error, t)
    : blocked && t(blocked);
  return (
    <>
      <Button
        variant="secondary"
        aria-disabled={why !== null || undefined}
        loading={request.pending && !asking}
        onClick={press}
      >
        {t("leftOut.bringBack")}
      </Button>
      {problem && !asking && (
        <p role="alert" className="type-small left-out-problem">
          {problem}
        </p>
      )}
      {asking && (
        <Dialog
          open
          title={t("leftOut.refusedTitle")}
          onClose={() => {
            if (!request.pending) setAsking(false);
          }}
          actions={
            <>
              <Button
                variant="secondary"
                disabled={request.pending}
                onClick={() => setAsking(false)}
              >
                {t("common.cancel")}
              </Button>
              <Button
                variant="primary"
                loading={request.pending}
                onClick={() => void go()}
              >
                {t("leftOut.bringBack")}
              </Button>
            </>
          }
        >
          <p>{t("leftOut.refusedText")}</p>
        </Dialog>
      )}
    </>
  );
}
