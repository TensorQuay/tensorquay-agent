import { useRef, type ComponentProps, type MouseEvent } from "react";

import { ApiError } from "../api/error";
import { useT } from "../i18n/I18nProvider";
import { Button } from "../ui/Button";
import { useOnGoneFocused } from "../ui/use-kept-focus";

import { notSentMessage } from "./action-failure";
import { RefusedModel } from "./RefusedModel";

/** Refusals that the same message meets again, however often it is sent. */
const isForGood = (error: Error | null | undefined) =>
  error instanceof ApiError &&
  ["body_too_large", "desktop_needs_docker"].includes(error.code);

/** Keeps an unconfirmed prompt visible, including an explicit retry after failure. */
export function OptimisticMessage({
  text,
  failed = false,
  inBox = false,
  message,
  cause,
  error,
  status = "sending",
  onRetry,
  onCancel,
  files,
  onDismiss,
  onGone,
}: {
  text: string;
  failed?: boolean;
  /** The message box holds this very text again, to edit or send: the card doesn't repeat it (WEB-U-781). */
  inBox?: boolean;
  message?: string | undefined;
  /** The gateway's one word for why its environment didn't start: an administrator's, who looks for it (WEB-U-822). */
  cause?: string | null | undefined;
  /** The refusal itself, for what its words alone can't offer. */
  error?: Error | null | undefined;
  status?: "sending" | "queued" | "starting";
  /** The press, for a page that asks where the focus was (WEB-U-591). */
  onRetry?: ((event?: MouseEvent<HTMLButtonElement>) => void) | undefined;
  /** Takes back a message still waiting for a slot or for its sandbox (WEB-U-167). */
  onCancel?: () => void;
  /** The gateway's own record of a message that wasn't sent (WEB-U-637): the files that go with it. */
  files?: readonly string[];
  /** Takes that record away. */
  onDismiss?: (() => void) | undefined;
  /** Its Cancel, Retry, Send again or Dismiss went while it had the focus: the page hands it on (WEB-U-586, WEB-U-590). */
  onGone?: (() => void) | undefined;
}) {
  const t = useT();
  return (
    <article className="user-message" aria-label={t("prompt.yours")}>
      {!(failed && inBox) && <p className="message-text">{text}</p>}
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
          {failed ? (
            error instanceof ApiError &&
            error.code === "model_settings_invalid" ? (
              <RefusedModel error={error} words={notSentMessage(message, t)} />
            ) : (
              notSentMessage(message, t)
            )
          ) : (
            t(status === "starting" ? "prompt.starting" : "prompt.sending")
          )}
        </p>
      )}
      {failed && cause && (
        <p className="type-label muted">{t("fail.cause", { cause })}</p>
      )}
      {/* Too long stays too long, and no Desktop comes up here: Retry could only fail again (WEB-U-816, WEB-U-845). */}
      {failed && onRetry && !isForGood(error) && (
        <MessageAction onClick={onRetry} onGone={onGone}>
          {t(files ? "composer.sendAgain" : "prompt.retry")}
        </MessageAction>
      )}
      {onDismiss && (
        <MessageAction onClick={onDismiss} onGone={onGone}>
          {t("composer.dismiss")}
        </MessageAction>
      )}
      {!failed && onCancel && (
        <MessageAction
          onGone={onGone}
          className="message-cancel"
          aria-label={t("prompt.cancelName")}
          onClick={onCancel}
        >
          {t("common.cancel")}
        </MessageAction>
      )}
    </article>
  );
}

/**
 * A message's own Retry, Send again, Dismiss or Cancel: a component of its own, so that the button going on its own (Retry once the retry
 * starts) runs its cleanup, and says so when it had the focus (WEB-U-590).
 */
function MessageAction({
  onGone,
  ...props
}: ComponentProps<typeof Button> & { onGone: (() => void) | undefined }) {
  const own = useRef<HTMLButtonElement>(null);
  useOnGoneFocused(own, onGone);
  return <Button ref={own} variant="ghost" {...props} />;
}
