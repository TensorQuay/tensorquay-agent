import type { MessageKey } from "../i18n/translate";

/** What happened, and what the person can do about it: every failure reads as both (found on a Mac before 17.0). */
export type Failure = {
  reason: MessageKey;
  next: MessageKey;
  /** What an administrator can do about it, where that is more than `next` (WEB-U-780). */
  admin?: MessageKey;
  /** What happened, as an administrator is told it, where that differs from `reason` (WEB-U-822). */
  adminReason?: MessageKey;
};

/** The gateway's own code, when the gateway refused the call itself ("gateway.<code> <status>"). */
export const gatewayCode = (reason: string) => {
  const first = reason.split(" ")[0] ?? "";
  return first.startsWith("gateway.") ? first.slice("gateway.".length) : null;
};

/** The failures' table, once it has loaded with the failure copy (WEB-U-706). */
export type Table = {
  knownFailure: (
    code: string,
    reason: string,
    provider?: string | null,
  ) => Failure | null;
  gatewayKnown: (code: string) => boolean;
};
export const loaded: { table: Table | null } = { table: null };

/** The table hands itself over as it loads. It imports nothing that runs, so a browser spec can read it in Node. */
export function provideTable(table: Table) {
  loaded.table = table;
}
