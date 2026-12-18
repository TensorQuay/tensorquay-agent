import { useT } from "../i18n/I18nProvider";
import { Button } from "../ui/Button";

import { notSentMessage } from "./action-failure";

/** Keeps an unconfirmed prompt visible, including an explicit retry after failure. */
export function OptimisticMessage({
  text,
  failed = false,
  message,
  status = "sending",
  onRetry,
  onCancel,
  files,
  onDismiss,
}: {
  text: string;
  failed?: boolean;
  message?: string | undefined;
  status?: "sending" | "queued" | "starting";
  onRetry?: () => void;
  /** Takes back a message still waiting for a slot or for its sandbox (WEB-U-167). */
  onCancel?: () => void;
  /** The gateway's own record of a message that wasn't sent (WEB-U-637): the files that go with it. */
  files?: readonly string[];
  /** Takes that record away. */
  onDismiss?: (() => void) | undefined;
}) {
  const t = useT();
  return (
    <article className="user-message" aria-label={t("prompt.yours")}>
      <p className="message-text">{text}</p>
      {files && files.length > 0 && (
        <p className="type-small muted">
          {files.map((path) => path.split("/").at(-1)).join(", ")}
        </p>
      )}
      {/* Waiting for a free slot is said once, in the header (WEB-U-161): the message adds no line of its own. */}
      {(failed || status !== "queued") && (
        <p
          className={failed ? "type-small muted" : "type-label muted"}
          role={failed && !files ? "alert" : undefined}
        >
          {failed
            ? notSentMessage(message, t)
            : t(status === "starting" ? "prompt.starting" : "prompt.sending")}
        </p>
      )}
      {failed && onRetry && (
        <Button variant="ghost" onClick={onRetry}>
          {t(files ? "composer.sendAgain" : "prompt.retry")}
        </Button>
      )}
      {onDismiss && (
        <Button variant="ghost" onClick={onDismiss}>
          {t("composer.dismiss")}
        </Button>
      )}
      {!failed && onCancel && (
        <Button
          variant="ghost"
          className="message-cancel"
          aria-label={t("prompt.cancelName")}
          onClick={onCancel}
        >
          {t("common.cancel")}
        </Button>
      )}
    </article>
  );
}
