import type { ReactNode } from "react";

/**
 * Text a person has written and not sent: when their session ends (WEB-E2E-173), and when they go to another page or
 * load this one again (WEB-E2E-184). Just before it the message box's text is written to this tab's storage; the box
 * takes it back when the same person is there again. Nothing is stored while typing. Every task page loads this file
 * first, so it holds only the open boxes and the question whether something is stored; store.ts and restore.ts load
 * when there is, or when the person begins to write (WEB-U-014).
 */
export const UNSENT_KEY = "tensorquay-unsent";

/** A message box on the page, as it stands now. */
export type OpenBox = {
  name: string;
  account: string | undefined;
  text: string;
  setText: (text: string) => void;
  /** The text of a message that is being sent, else null. */
  sending: string | null;
  files: boolean;
  /** New task: the box to which the text belongs if the page goes before its message is on its way. */
  making?: string | null;
  /** What a channel's box is writing: a message, a proposal or a to-do. */
  mode?: string;
  setMode?: (mode: string) => void;
  /** Shows the line about files that weren't kept. */
  showLost: (line: ReactNode) => void;
  /** Called after each change of the box while its returned text is watched. */
  changed?: (() => void) | undefined;
  /** It has held something: only then does an empty box mean that nothing is left to keep. */
  begun?: boolean;
  /** What it held as the page went live, typed while the box still looked empty; until the box is emptied. */
  early?: string | undefined;
  /** Its kept text waits for an input method at work in it: until then the storage holds that text. */
  waits?: boolean;
  /** The text the person gave up, by signing out, New task, or with a task they deleted: not kept, unless they write on. */
  left?: string;
};
export const unsent = {
  boxes: new Set<OpenBox>(),
  /** A text may be in this page's memory only (store.ts), or a box that had one just left: a box mounted again asks. */
  returned: false,
  /** Whose boxes they are. */
  account: undefined as string | undefined,
  /** The message box's text as the page goes live, on its way to the box's `early` (use-unsent.ts). */
  early: undefined as string | undefined,
};

/** What keeps and returns the texts. A box loads it when the person begins to write: later it may not load any more. */
export const late = () => import("./restore");

/** Loads what a box needs to take its text back, and what drops an old one, only when something is stored. */
export function wakeUnsent(box?: OpenBox): void {
  try {
    if (unsent.returned || sessionStorage.getItem(UNSENT_KEY))
      void late().then(
        ({ restoreUnsent }) => restoreUnsent(box),
        () => undefined,
      );
  } catch {
    // Storage refused: nothing was kept.
  }
}

/** Goes to sign-in, the open boxes' texts kept first; without them if what keeps them doesn't load within 3 s. */
export function leaveForSignIn(path: string, operation: string): void {
  const go = () => window.location.assign(path);
  if (!unsent.boxes.size) return go();
  const timer = setTimeout(go, 3000);
  void late()
    .then(({ keepUnsent }) => keepUnsent(operation))
    .catch(() => undefined)
    .then(() => {
      clearTimeout(timer);
      go();
    });
}
