import type { TimedLine } from "../teams/TeamOnPage";

/** What a Desktop's screen adds to its task's page (ADR-0039 §6), as the page's own parts read it (WEB-U-749). */
export type ScreenOutputs = {
  /** Its notices as quiet lines among the turns, in time order. */
  lines: readonly TimedLine[];
  /** The person has it now: the gateway holds every message until the hand-back. */
  takenOver: boolean;
  /** Its browser may still hold a sign-in. */
  signInMayRemain: boolean;
  /** Handed back, and nothing has run since. */
  handedBack: boolean;
};

/** Before the layer has read anything, and on every task without a Desktop: a sign-in may remain, as it can't tell. */
export const NO_SCREEN: ScreenOutputs = {
  lines: [],
  takenOver: false,
  signInMayRemain: true,
  handedBack: false,
};
