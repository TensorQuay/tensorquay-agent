"use client";

import { type ReactNode, useEffect, useState } from "react";

import { useT } from "../i18n/I18nProvider";

import "./waiting-catalogue";

/**
 * When the gateway wakes an agent again whose runs failed in a row (GW-I-618, WEB-U-811): the time, and once that is over
 * that it is near, as the gateway looks every few seconds. The row goes when the run starts.
 */
export function NextTry({ at }: { at: string }) {
  const t = useT();
  const { words, soon } = useTime(at);
  return (
    <Line>
      {soon
        ? t("composer.nextTrySoon")
        : t("composer.nextTry", { time: words(at, false) })}
    </Line>
  );
}

/**
 * What an agent team, a channel or a watcher has for this agent waits, as its environment didn't start (WEB-U-950): since
 * when, and when the gateway tries again by itself. The row goes as soon as an environment starts.
 */
export function StartsAgain({ since, at }: { since: string; at: string }) {
  const t = useT();
  const { words, soon } = useTime(at);
  const today = new Date(since).toDateString() === new Date().toDateString();
  const began = words(since, !today);
  return (
    <Line>
      {soon
        ? t("composer.startsAgainSoon", { since: began })
        : t("composer.startsAgain", {
            since: began,
            time: words(at, false),
          })}
    </Line>
  );
}

function Line({ children }: { children: ReactNode }) {
  return (
    <li className="type-small composer-queued">
      <span className="composer-queued-line muted">{children}</span>
    </li>
  );
}

/** Whether `at` has come, and a time in words, with its day or without. */
function useTime(at: string) {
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
  const words = (value: string, day: boolean) =>
    new Intl.DateTimeFormat(t.locale, {
      ...(day ? { dateStyle: "medium" } : {}),
      timeStyle: "short",
    }).format(new Date(value));
  return { words, soon: over === time };
}
