import { loadFailures, loadsWithFailures } from "../i18n/translate";

import { type Failure, loaded } from "./failure-registry";

export { type Failure, gatewayCode } from "./failure-registry";

// The table of failures and their words arrives with the failure copy, in one go (WEB-U-014, WEB-U-392).
loadsWithFailures(() => import("./failure-table"));

/**
 * Until the table is here: failure words, which show nothing until the copy and the table arrive together, never a
 * wrong sentence; the page then renders again (WEB-U-619 says what to do meanwhile).
 */
const ARRIVING: Failure = {
  reason: "fail.internal",
  next: "fail.internalNext",
};

/** The plain words for a failure, or null for a code this web doesn't know. */
export function knownFailure(
  code: string,
  reason: string,
  provider?: string | null,
): Failure | null {
  if (loaded.table) return loaded.table.knownFailure(code, reason, provider);
  loadFailures();
  return ARRIVING;
}

/** Whether the page has words for a gateway code; until the table is here, no code line shows. */
export const gatewayKnown = (code: string) =>
  loaded.table?.gatewayKnown(code) ?? true;
