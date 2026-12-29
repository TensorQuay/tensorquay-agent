import { createElement } from "react";

import { unanswered } from "../transcript/unanswered";

import { unsent, UNSENT_KEY, type OpenBox } from "./boxes";
import { FilesLost } from "./FilesLost";

/**
 * A longer text isn't kept, and never cut. Far more than one message takes: a long paste stays until its person
 * shortened it or made a file of it (WEB-U-850). A browser holds about five million characters for a tab.
 */
export const UNSENT_MAX = 1_000_000;
export type Unsent = {
  account: string;
  text: string;
  /** Files were attached: they aren't kept, and the box says so. */
  files: boolean;
  mode: string;
  /** When it was kept, in milliseconds. */
  at: number;
  /** New task's message, kept before it was on its way: the page's own copy, never what its person wrote there. */
  first?: true;
};
/** Texts already back in their box and no longer in storage: a box mounted again takes its text from here. */
export const returned = new Map<string, Unsent>();
/** The requests that send a box's text: their own 401 says that the message didn't arrive. */
const SENDS = /^(message|createConversation|channelPost|teamAnswer)$/;

/** How long a kept text waits for its person. */
export const UNSENT_LIFE_MS = 12 * 60 * 60 * 1000;
let timer: ReturnType<typeof setTimeout> | undefined;

const isUnsent = (value: unknown): value is Unsent => {
  if (typeof value !== "object" || value === null) return false;
  const one = value as Partial<Unsent>;
  return (
    typeof one.account === "string" &&
    typeof one.text === "string" &&
    typeof one.files === "boolean" &&
    typeof one.mode === "string" &&
    typeof one.at === "number"
  );
};
/** Within its 12 hours; a time ahead of the clock isn't trusted. */
const alive = (one: Unsent) => {
  const age = Date.now() - one.at;
  return age >= 0 && age < UNSENT_LIFE_MS;
};

function read(): Map<string, Unsent> {
  try {
    const value: unknown = JSON.parse(
      sessionStorage.getItem(UNSENT_KEY) ?? "{}",
    );
    return new Map(
      Object.entries(value ?? {}).filter((entry): entry is [string, Unsent] =>
        isUnsent(entry[1]),
      ),
    );
  } catch {
    return new Map();
  }
}
/** Writes them all; a storage that is full gives up the longest first, so one long paste costs no other box its text. */
function write(kept: Map<string, Unsent>): void {
  const fit = new Map(kept);
  for (;;)
    try {
      if (!kept.size) sessionStorage.removeItem(UNSENT_KEY);
      // Nothing of them fits: what is stored stays as it is.
      else if (fit.size)
        sessionStorage.setItem(
          UNSENT_KEY,
          JSON.stringify(Object.fromEntries(fit)),
        );
      return;
    } catch {
      const [longest] = [...fit].sort(
        ([, a], [, b]) => b.text.length - a.text.length,
      );
      // Even its emptying was refused.
      if (!longest) return;
      fit.delete(longest[0]);
    }
}

/**
 * Removes what is over its 12 hours, and what isn't `account`'s when that is given (another person signed in on this
 * browser); answers the rest. Asks itself again when the next one is over, so a tab left on sign-in drops it too.
 */
export function sweepUnsent(account?: string): Map<string, Unsent> {
  const kept = read();
  for (const texts of [kept, returned])
    for (const [name, one] of texts)
      if (!alive(one) || (account !== undefined && one.account !== account))
        texts.delete(name);
  write(kept);
  clearTimeout(timer);
  if (kept.size) {
    const next = Math.min(...[...kept.values()].map((one) => one.at));
    timer = setTimeout(
      () => sweepUnsent(),
      Math.max(0, next + UNSENT_LIFE_MS - Date.now()),
    );
  }
  return kept;
}

/** A text's end: sent, changed, or the person began another. */
export function dropUnsent(name: string): void {
  returned.delete(name);
  const kept = read();
  if (kept.delete(name)) write(kept);
}

/**
 * New task's message is on its way and may arrive, so the copy kept of it goes (WEB-U-623). What its person wrote in
 * that box meanwhile stays, also in the same words.
 */
export function dropFirst(name: string): void {
  if ((read().get(name) ?? returned.get(name))?.first) dropUnsent(name);
}

/** The text is in its box: it leaves the storage, and stays in this page's memory until it is changed or sent. */
export function settleUnsent(name: string, one: Unsent): void {
  dropUnsent(name);
  returned.set(name, one);
  unsent.returned = true;
}

/** What a box has to keep, or null: nothing in it, too long, or left by its person. */
const entry = (box: OpenBox, text: string, files: boolean): Unsent | null =>
  box.account &&
  (text || files) &&
  text.length <= UNSENT_MAX &&
  text !== box.left
    ? {
        account: box.account,
        text,
        files,
        mode: box.mode ?? "",
        at: Date.now(),
        ...(box.making && { first: true }),
      }
    : null;

/** The page is on its way to sign-in and its texts are kept: it changes nothing more as it goes. */
let going = false;

/**
 * A box leaves the page, or the page itself goes: what it holds is kept for this tab (WEB-U-623), also in this page's
 * memory, should the storage refuse. A message on its way isn't kept, it may have arrived; what was written behind it
 * is. Nothing in a box that held something: it was sent or emptied, so nothing stays.
 */
export function keepBox(box: OpenBox): void {
  if (going || !box.begun || !box.account || box.waits) return;
  const sending = box.sending !== null;
  const one = entry(
    box,
    box.text === box.sending ? "" : box.text,
    box.files && !sending,
  );
  dropUnsent(box.name);
  if (!one) return;
  returned.set(box.name, one);
  write(read().set(box.name, one));
}

/**
 * Keeps what an open box holds while nobody sees it. New task's message whose task is being made, or whose files go up,
 * surely hasn't gone: it is kept for the box it will belong to, and there only.
 */
export function keepOpen(box: OpenBox): void {
  if (!box.making || box.sending === null) return keepBox(box);
  keepBox({
    ...box,
    name: box.making,
    text: box.sending,
    sending: null,
    begun: true,
  });
  if (box.making !== box.name) dropFirst(box.name);
}

/** The field in which an input method is at work: its text can't be changed now. */
let composing: EventTarget | null = null;
/** A field taken away in the middle of a word never says that the word ended. */
export const inputMethodBusy = () =>
  composing instanceof Node && composing.isConnected;
let signedOut = 0;

/** Text comes before what the focused box holds: the caret stays at its place in the person's own words. */
function keepCaret(box: OpenBox, now: string, next: string): void {
  const field = document.activeElement;
  if (!(field instanceof HTMLTextAreaElement) || field.value !== now) return;
  const { selectionStart, selectionEnd } = field;
  const by = next.length - now.length;
  const { changed } = box;
  // Once the box shows the new text, before anything is drawn.
  box.changed = () => {
    box.changed = changed;
    changed?.();
    field.setSelectionRange(selectionStart + by, selectionEnd + by);
  };
}

/** Puts `text` in its box in front of `now`, what the person wrote there. */
export function setBefore(box: OpenBox, now: string, next: string): void {
  keepCaret(box, now, next);
  box.setText(next);
}

/**
 * Gives a text back that its person had sent and left, and that was refused: first in its box, before what they wrote
 * meanwhile, or kept for it (WEB-U-626). It waits for an input method and for another message on its way.
 */
export function returnText(name: string, text: string, files: boolean): void {
  const { account } = unsent;
  if (!account) return;
  const join = (now: string) =>
    !now || now === text || now.startsWith(`${text}\n\n`)
      ? now || text
      : `${text}\n\n${now}`;
  const box = [...unsent.boxes].find(
    (one) => one.name === name && one.account === account,
  );
  if (!box) {
    const last = read().get(name) ?? returned.get(name);
    const one = {
      account,
      files: files || Boolean(last?.files),
      mode: last?.mode ?? "",
      text: join(last?.account === account ? last.text : ""),
      at: Date.now(),
    };
    returned.set(name, one);
    write(read().set(name, one));
    unsent.returned = true;
    return;
  }
  if (inputMethodBusy() || box.sending !== null) {
    const session = signedOut;
    setTimeout(() => {
      if (session === signedOut) returnText(name, text, files);
    }, 100);
    return;
  }
  const now = box.text;
  setBefore(box, now, join(now));
  if (files) box.showLost(createElement(FilesLost));
}

/** The box's own thing is deleted: its text goes too. */
export function forgetBox(name: string): void {
  dropUnsent(name);
  for (const box of unsent.boxes) if (box.name === name) box.left = box.text;
}

/** Called just before the page goes to sign-in, with the request that was refused. */
export function keepUnsent(operation: string): void {
  going = true;
  const kept = read();
  for (const box of unsent.boxes) {
    // A message still on its way when another request is refused may have arrived: it isn't kept as unsent.
    if (box.sending !== null && !SENDS.test(operation)) continue;
    const one = entry(box, box.sending ?? box.text, box.files);
    if (one) kept.set(box.name, one);
  }
  write(kept);
}

/** Sign out is a choice: nothing stays, and the page's texts aren't kept if its session then ends. */
export function forgetUnsent(): void {
  signedOut++;
  unanswered.clear();
  returned.clear();
  for (const box of unsent.boxes) box.left = box.sending ?? box.text;
  write(new Map());
}

// The page goes, or the tab goes to the background, where a phone may end it without another word. Shown again, its
// boxes still hold their texts, so those leave the storage. A sleeping computer holds its timers back: look again then.
if (typeof document !== "undefined") {
  const leave = () => {
    for (const box of unsent.boxes) keepOpen(box);
  };
  for (const name of ["compositionstart", "compositionupdate"])
    document.addEventListener(name, (event) => {
      composing = event.target;
    });
  document.addEventListener("compositionend", () => {
    composing = null;
  });
  window.addEventListener("pagehide", leave);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") return leave();
    going = false;
    for (const box of unsent.boxes) {
      if (box.begun && !box.waits) dropUnsent(box.name);
      if (box.making) dropUnsent(box.making);
    }
    sweepUnsent();
  });
}
