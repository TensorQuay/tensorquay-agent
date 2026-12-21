import type { Error as ApiErrorBody } from "../protocol/generated/api";
import { parseApi } from "../protocol/validate";

/** One named problem in a `400` body: the field and a reason code from a closed list (ADR-0028). */
export type FieldProblem = { field: string; reason: string };
/** What still uses a template, on `409 template_in_use` (ADR-0032). */
export type InUse = NonNullable<ApiErrorBody["error"]["in_use"]>;

/** The database's trouble behind a `503 store_unavailable` (the database-stops design, D5). */
export type StoreReason = NonNullable<ApiErrorBody["error"]["reason"]>;

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly retryAfter?: number,
    readonly details: readonly FieldProblem[] = [],
    readonly inUse?: InUse,
    /** Why a `503 store_unavailable` came: the database can't be reached, its disk is full, or it is newer. */
    readonly reason?: StoreReason,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

// The error body's validator loads with the first failed request, off a task page's first scripts (WEB-U-472); a load
// that fails leaves the body unreadable, as an invalid one is, and the bounded local message stands.
const validators = () => import("../protocol/generated/validators.error");

export async function failure(
  status: number,
  headers: Headers,
  body: unknown,
): Promise<ApiError> {
  await validators().catch(() => undefined);
  let details: FieldProblem[] = [];
  let inUse: InUse | undefined;
  let reason: StoreReason | undefined;
  let code = "invalid_response";
  let message = "The server response could not be read. Please try again."; // copy-lint: not user copy
  try {
    const response = parseApi(body, "Error");
    code = response.error.code;
    message = response.error.message;
    // Field problems are a list; an agent team's runtime routes answer an object, which no browser route meets.
    details = Array.isArray(response.error.details)
      ? response.error.details
      : [];
    inUse = response.error.in_use;
    reason = response.error.reason;
  } catch {
    /* Invalid error bodies use the bounded local message. */
  }
  const retry = headers.get("retry-after");
  const seconds =
    retry == null
      ? undefined
      : /^\d+$/.test(retry)
        ? Number(retry)
        : Math.ceil((Date.parse(retry) - Date.now()) / 1000);
  return new ApiError(
    status,
    code,
    message,
    seconds !== undefined && Number.isFinite(seconds)
      ? Math.max(0, seconds)
      : undefined,
    details,
    inUse,
    reason,
  );
}

/**
 * Whether the gateway said that this isn't there or isn't this person's to see (404, 403), which trying again doesn't
 * change. Anything else is only a read that failed: what is on the screen stays (WEB-U-622).
 */
export function isGone(error: unknown): boolean {
  return (
    error instanceof ApiError && (error.status === 404 || error.status === 403)
  );
}
