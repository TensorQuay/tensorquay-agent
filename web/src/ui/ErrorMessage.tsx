"use client";

import { ApiError, type StoreReason } from "../api/error";
import { useOutOfReach, useSlowReach } from "../api/use-reach";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";

/** Error codes with their own copy; any other code gets the generic sentence, never the gateway's diagnostic. */
const COPY: Readonly<Record<string, MessageKey>> = {
  network: "error.network",
  timeout: "error.timeout",
  cancelled: "error.cancelled",
  invalid_response: "error.invalid_response",
  randomness_unavailable: "error.randomness_unavailable",
  request_failed: "error.request_failed",
  rate_limited: "error.rate_limited",
  // GW-I-147: the gateway uses no key it can't record the use of.
  key_use_unrecorded: "error.key_use_unrecorded",
  copy_failed: "error.copy_failed",
};

/** A `503 store_unavailable` by its reason; one with none (an older server) is the database that can't be reached. */
const STORE: Readonly<Record<StoreReason, MessageKey>> = {
  unreachable: "store.unreachable",
  disk_full: "store.diskFull",
  newer_database: "store.newerDatabase",
  slow: "store.slow",
};

/** Announces an actionable error once, in the reader's language, with the gateway's retry delay when supplied. */
export function ErrorMessage({ error }: { error: Error | string | null }) {
  const t = useT();
  const out = useOutOfReach();
  const slow = useSlowReach();
  if (!error) return null;
  // The database's trouble says why, with no countdown: the wait is the database's, not a second's (D6).
  if (error instanceof ApiError && error.code === "store_unavailable")
    return (
      <p role="alert" className="error-message type-small">
        {t(STORE[error.reason ?? "unreachable"])}
      </p>
    );
  const message =
    typeof error === "string"
      ? error
      : error instanceof ApiError
        ? // A server error reads as one, whatever its body held (finding 3).
          t(
            error.status >= 500 && error.code === "invalid_response"
              ? "error.server"
              : // Trying again can't help while no request of the page gets through (WEB-U-729).
                (out || slow) &&
                  (error.code === "network" || error.code === "timeout")
                ? slow
                  ? "error.notYet"
                  : "error.unreached"
                : (COPY[error.code] ?? "error.generic"),
          )
        : error.message;
  const delay = error instanceof ApiError ? error.retryAfter : undefined;
  return (
    <p role="alert" className="error-message type-small">
      {message}
      {delay !== undefined
        ? ` ${t("error.retryAfter", { seconds: Math.ceil(delay) })}`
        : ""}
    </p>
  );
}
