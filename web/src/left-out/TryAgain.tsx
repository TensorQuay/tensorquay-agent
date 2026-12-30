import { useRef, useState } from "react";

import { useT } from "../i18n/I18nProvider";
import { Button } from "../ui/Button";

import "./catalogue";
import type { Going } from "./go-back";

/**
 * Under the newest turn when the model wasn't reached, or its key was refused (WEB-U-900): one press asks once, as a
 * message of the person's that stands in the task. Nothing asks by itself (decided on 29 Dec 2026). The agent reads with
 * it whatever has no answer yet, a watcher's reports too.
 */
export function TryAgain({ going }: { going: Going }) {
  const t = useT();
  const row = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<"ready" | "asking" | "asked">("ready");
  // Asked, it is gone, also while no run has begun yet: from there on the message itself stands on the page.
  if (state === "asked" || going.waits || (going.works && state === "ready"))
    return null;
  const ask = async () => {
    setState("asking");
    // The box and its files stay as they are: this message didn't come from there.
    const sent = await going
      .page()
      .actions.send(t("leftOut.tryAgainText"), [], true, true);
    // The focus stays at the turn when the button goes.
    if (sent && row.current?.contains(document.activeElement))
      row.current
        .closest<HTMLElement>("[data-turn]")
        ?.focus({ preventScroll: true });
    setState(sent ? "asked" : "ready");
  };
  return (
    <div className="row" ref={row}>
      <Button
        variant="secondary"
        loading={state === "asking"}
        aria-label={t("leftOut.tryAgainName")}
        onClick={() => void ask()}
      >
        {t("common.tryAgain")}
      </Button>
    </div>
  );
}
