import { api, type ApiClient } from "../api/client";
import { parseApi } from "../protocol/validate";
import "../protocol/generated/validators.access";

/**
 * The gateway hashes the new password and waits for the account's row lock before it answers (ADR-0043), which can
 * take longer than a plain request's 10 s: the accept waits a minute.
 */
export const ACCEPT_TIMEOUT_MS = 60_000;

/** Whose a reset link is, while it can still be used; any unusable link is `reset_invalid`. */
export const lookupPasswordResetOf =
  (client: ApiClient) => (token: string, signal?: AbortSignal) =>
    client.request(
      "lookupPasswordReset",
      (value) => parseApi(value, "PasswordResetFor"),
      { body: JSON.stringify({ token }), signal },
    );
export const lookupPasswordReset = lookupPasswordResetOf(api);

/** Sets the link's person's password; nobody is signed in by it. */
export const acceptPasswordResetOf =
  (client: ApiClient) =>
  (token: string, newPassword: string, signal?: AbortSignal) =>
    client.request("acceptPasswordReset", () => undefined, {
      body: JSON.stringify({ token, new_password: newPassword }),
      signal,
      timeoutMs: ACCEPT_TIMEOUT_MS,
    });
export const acceptPasswordReset = acceptPasswordResetOf(api);
