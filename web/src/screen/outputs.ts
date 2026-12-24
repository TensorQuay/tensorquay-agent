import type { TimedLine } from "../teams/TeamOnPage";

/** What a Desktop's screen adds to its task's page (ADR-0039 §6), as the page's own parts read it (WEB-U-749). */
export type ScreenOutputs = {
  /** Its notices as quiet lines among the turns, in time order. */
  lines: readonly TimedLine[];
  /** Somebody has it now: the gateway holds every message until the hand-back. Null until the notices have been read. */
  takenOver: boolean | null;
  /** Its browser may still hold a sign-in. */
  signInMayRemain: boolean;
  /** Handed back, and nothing has run since. */
  handedBack: boolean;
};

/** On a task without a Desktop. */
export const NO_SCREEN: ScreenOutputs = {
  lines: [],
  takenOver: false,
  signInMayRemain: true,
  handedBack: false,
};

/** Before the layer has read anything, or while it can't load: it can't tell who has the desktop. */
export const UNREAD_SCREEN: ScreenOutputs = { ...NO_SCREEN, takenOver: null };
