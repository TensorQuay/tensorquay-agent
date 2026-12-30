"use client";

import { useEffect, useState } from "react";

import { useT } from "../i18n/I18nProvider";

import "./waiting-catalogue";

/**
 * When the gateway wakes an agent again whose runs failed in a row (GW-I-618, WEB-U-811): the time, and once that is over
 * that it is near, as the gateway looks every few seconds. The row goes when the run starts.
 */
export function NextTry({ at }: { at: string }) {
  const t = useT();
  const time = Date.parse(at);
  // The time whose turn has come: another time has its own.
  const [over, setOver] = useState<number | null>(null);
  useEffect(() => {
    const timer = setTimeout(
      () => setOver(time),
      Math.max(0, time - Date.now()),
    );
    return () => clearTimeout(timer);
  }, [time]);
  return (
    <li className="type-small composer-queued">
      <span className="composer-queued-line muted">
        {over === time
          ? t("composer.nextTrySoon")
          : t("composer.nextTry", {
              time: new Intl.DateTimeFormat(t.locale, {
                timeStyle: "short",
              }).format(new Date(time)),
            })}
      </span>
    </li>
  );
}
