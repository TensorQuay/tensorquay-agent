import { useEffect, useState } from "react";

import { useT } from "../i18n/I18nProvider";

import type { RunStatus } from "./types";
import "./turns-catalogue";

/** Where a sentence's time goes, split out so the time is an element of its own. */
const TIME_MARK = "\u0000";
/** How a run ended, in words that hold its time. */
const ENDED = {
  completed: "turnTime.answered",
  silent: "turnTime.finished",
  cancelled: "turnTime.stopped",
  failed: "turnTime.failed",
} as const;

/**
 * The reader's own form of the page's language: their browser's, where it names a region ("en-SG" for a page in "en"),
 * so the day, the month and the clock stand as they do where the reader is. A page's language that names its own form
 * ("zh-Hans") keeps it.
 */
function readerLocale(locale: string): string {
  if (locale.includes("-")) return locale;
  return (
    navigator.languages.find((tag) => tag.startsWith(`${locale}-`)) ?? locale
  );
}

/** A frame's time as a date; `null` for one that can't be read. */
const read = (value: string) => {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
};

/** Whether the locale writes nine o'clock as "09:05", not "9:05", as its own short time does. */
const padsHours = (locale: string) =>
  new Intl.DateTimeFormat(locale, { timeStyle: "short" })
    .format(new Date(2000, 0, 1, 9, 5))
    .includes("09");

/**
 * A moment beside its turn (WEB-U-653): the time alone today, with the day before that, and the year when it isn't this
 * one, all in the reader's time zone. `null` for one that can't be read.
 */
export function shortMoment(
  value: string,
  locale: string,
  now: Date,
): string | null {
  const date = read(value);
  if (!date) return null;
  const thisYear = date.getFullYear() === now.getFullYear();
  const today = thisYear && date.toDateString() === now.toDateString();
  return new Intl.DateTimeFormat(locale, {
    ...(today ? {} : { day: "numeric", month: "short" }),
    ...(thisYear ? {} : { year: "numeric" }),
    hour: padsHours(locale) ? "2-digit" : "numeric",
    minute: "2-digit",
  }).format(date);
}

/** The whole moment, with the weekday and the time zone. */
export function fullMoment(value: string, locale: string): string {
  return new Intl.DateTimeFormat(locale, {
    weekday: "long",
    day: "numeric",
    month: "long",
    year: "numeric",
    hour: padsHours(locale) ? "2-digit" : "numeric",
    minute: "2-digit",
    timeZoneName: "short",
  }).format(new Date(value));
}

/** The current moment, renewed at each midnight of the reader's: yesterday's times then say their day. */
export function useToday(): Date {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const midnight = new Date(now);
    midnight.setHours(24, 0, 0, 0);
    const timer = setTimeout(
      () => setNow(new Date()),
      Math.max(1000, midnight.getTime() - Date.now()),
    );
    return () => clearTimeout(timer);
  }, [now]);
  return now;
}

/** One moment: short on the page, whole for a screen reader, on hover and on the keyboard's focus. */
function Moment({ at, now }: { at: string; now: Date }) {
  const t = useT();
  const locale = readerLocale(t.locale);
  const full = fullMoment(at, locale);
  return (
    <span className="hint-anchor">
      {/* Focusable, though it does nothing: the whole moment has no other way to a person without a mouse. */}
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex */}
      <time dateTime={at} tabIndex={0}>
        {/* In words of its own, not a label: a time element takes no name from one. */}
        <span aria-hidden="true">{shortMoment(at, locale, now)}</span>
        <span className="sr-only">{full}</span>
      </time>
      <span className="hint type-small" aria-hidden="true">
        {full}
      </span>
    </span>
  );
}

/** Whether `RunEnded` says anything for `at`. */
export const saysEnd = (at: string | null) => at !== null && read(at) !== null;

/** When the agent got a message, under it (WEB-U-651). */
export function MessageTime({
  at,
  now,
  side,
}: {
  at: string;
  now: Date;
  /** Whose side of the page the message stands on. */
  side: "person" | "agent";
}) {
  if (!read(at)) return null;
  return (
    <p className="message-time type-label muted" data-side={side}>
      <Moment at={at} now={now} />
    </p>
  );
}

/** When and how a run ended, before its answer's summary (WEB-U-652); nothing while it goes. */
export function RunEnded({
  status,
  silent,
  at,
  now,
}: {
  status: RunStatus;
  /** It completed without an answer, so it doesn't say that it answered (WEB-U-955). */
  silent: boolean;
  at: string | null;
  now: Date;
}) {
  const t = useT();
  if (
    at === null ||
    !read(at) ||
    (status !== "completed" && status !== "cancelled" && status !== "failed")
  )
    return null;
  const [before, after] = t(ENDED[silent ? "silent" : status], {
    time: TIME_MARK,
  }).split(TIME_MARK);
  return (
    <p className="turn-ended type-label muted">
      {before}
      <Moment at={at} now={now} />
      {after}
    </p>
  );
}
