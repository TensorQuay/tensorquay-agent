import { ChevronDown } from "lucide-react";
import { useEffect, useId, useState, type ReactNode } from "react";

import { useT } from "../i18n/I18nProvider";
import type { LeftOutPart } from "../protocol/generated/protocol";
import { Icon } from "../ui/Icon";

import { heard, putBack } from "./box";
import { BringBack } from "./BringBack";
import "./catalogue";
import type { GoBack } from "./go-back";

/**
 * A part of the task that its person left out (ADR-0048, WEB-U-737): one line in its place, which says how many messages it
 * holds and that the agent doesn't see them, with Bring back. Opened, it can be read; its turns are drawn only then.
 * One that this page had asked for, and whose answer was lost on the way, does the rest as it shows (WEB-U-738).
 */
export function LeftOutFold({
  part,
  messages,
  refused,
  goBack,
  children,
}: {
  part: LeftOutPart;
  messages: number;
  /** One of them was refused by the provider. */
  refused: boolean;
  goBack: GoBack | null;
  children: ReactNode;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const kept = useId();
  useEffect(() => {
    const change = goBack && heard(goBack.id, part);
    if (!change) return;
    putBack(goBack.id, change.from, change.own, goBack.box());
    goBack.done({
      said: t("leftOut.saidOut", { count: change.count }),
      focus: "box",
    });
  }, [goBack, part, t]);
  return (
    <section className="left-out" aria-label={t("leftOut.region")}>
      <div className="left-out-line">
        <button
          type="button"
          className="activity-toggle type-small"
          aria-expanded={open}
          aria-controls={kept}
          onClick={() => setOpen(!open)}
        >
          <Icon glyph={ChevronDown} />
          <span>
            {t("leftOut.count", { count: messages })}
            <span className="muted"> · {t("leftOut.unseen")}</span>
          </span>
        </button>
        {goBack && (
          <BringBack
            part={part}
            messages={messages}
            refused={refused}
            goBack={goBack}
          />
        )}
      </div>
      <div id={kept} className="left-out-kept" hidden={!open}>
        {open && children}
      </div>
    </section>
  );
}
