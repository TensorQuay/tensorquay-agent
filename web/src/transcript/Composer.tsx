"use client";

import { ArrowUp, Square } from "lucide-react";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { AttachButton } from "../files/AttachButton";
import { AttachmentChips } from "../files/AttachmentChips";
import { MAX_ATTACHMENTS, type Attachments } from "../files/use-attachments";
import { useDrop } from "../files/use-drop";
import { usePaste } from "../files/use-paste";
import { useT } from "../i18n/I18nProvider";
import type { QueuedMessage } from "../protocol/generated/api";
import type { SandboxState } from "../protocol/generated/protocol";
import type { MenuAction } from "../ui/ActionMenu";
import { Button } from "../ui/Button";
import { IconAction } from "../ui/IconAction";
import { Textarea } from "../ui/Textarea";
import { useCoarsePointer } from "../ui/use-coarse-pointer";
import { useKeptFocus, useOnGoneFocused } from "../ui/use-kept-focus";

import { focusFree } from "./carried-focus";
import { ComposerHandoff } from "./composer-handoff";
import { useNewestInView } from "./newest-in-view";
import { notStarted } from "./not-started";
import { composerReason } from "./presentation";
import { warmTurns } from "./turns-loader";
import type { Transcript } from "./types";
import { useComposerSize } from "./use-composer-size";

type Props = {
  /**
   * The task's record says the run ended while the stream still shows it going (WEB-U-414, WEB-U-468): the box is
   * a Send, never a Stop, and the stream catches up behind it.
   */
  ended?: boolean;
  run: Transcript["run"];
  sandbox: SandboxState;
  /** What a queued task waits for: a desktop wait says when one frees. */
  queue?: Transcript["queue"] | undefined;
  /** A team's words for a wait for the workspace, a turn on the lead's files; null until its layer has loaded, undefined in no team (WEB-U-410). */
  teamWait?: string | null | undefined;
  sending: boolean;
  cancelling: boolean;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => Promise<void>;
  /** What Stop does here, when it's more than the run (a lead whose helpers work): its tooltip and description. */
  stopHint?: string | null;
  value?: string;
  onChange?: (value: string) => void;
  initial?: boolean;
  disabledReason?: string | null;
  /** New task's box had the focus at the first message's Enter: this box takes it on mounting (WEB-U-579). */
  focusOnArrival?: boolean;
  /** The arrival was used: the focus given, or left where the person put it. */
  onArrived?: () => void;
  canSend?: boolean;
  /** Files for the next message; absent where there is no task to upload into yet. */
  attachments?: Attachments;
  /** What else "+" offers (New task's Workspace… and Agent profile…). */
  more?: readonly MenuAction[] | undefined;
  /** Chips above the text for what "+" added (a workspace, a profile), each with its ×. */
  chips?: ReactNode;
  /**
   * Messages waiting for the running run (GW-I-129): while the agent works the box stays usable, and Send
   * after this (or Enter) sends a message the gateway holds until the run ends. Its author or the task's owner can
   * cancel it; a failed or stopped run drops it, to send again or dismiss.
   */
  held?: HeldMessages;
  /** A quiet line over the box about where a message goes (a helper's page: the lead sees it, WEB-U-223). */
  notice?: string | null;
  /** The person has no tasks yet: the placeholder's second line says how to send, never on a touch screen (WEB-U-431). */
  keyHint?: boolean;
  /**
   * Whether attached files alone can be sent (WEB-U-566). False while the box answers a team lead's question, which
   * takes words only: a standard line there would be the person's answer, and the files would stay behind.
   */
  filesAlone?: boolean;
  /** The text came back after signing in again, the files attached to it didn't: the line that says so. */
  filesLost?: ReactNode;
};
export type HeldMessages = {
  held: readonly QueuedMessage[];
  dropped: readonly QueuedMessage[];
  /** The signed-in person's id: someone else's message says whose it is. */
  me: string | null;
  /** Whether this person may cancel or dismiss it: its author, or the task's owner. */
  canCancel: (message: QueuedMessage) => boolean;
  notice: string | null;
  /** The task is taken over (ADR-0039 §6): a held message goes when the desktop is handed back, not after a run. */
  untilHandBack?: boolean;
  /** A leading lead's page (WEB-U-402): the lead reads a held message at its next check of the team, in these words. */
  line?: ((text: string, author: string | null) => string) | null;
  onCancel: (id: string) => void;
  onSendAgain: (message: QueuedMessage) => void;
  /** Send now: stops the run, and every waiting message goes out as the next turn (none is dropped). */
  onSendNow?: (() => void) | null;
};
const NONE: readonly QueuedMessage[] = [];
const maximumCharacters = 60000; // Leaves room for the JSON envelope in the gateway's 256 KiB action limit.

/** One paper card carries the draft and Send/Sending/Stop state; a rejected send restores its captured draft. */
/** Whose a turn no person typed is (ADR-0042), as the transcript names it. */
function originLabel(
  origin: NonNullable<QueuedMessage["origin"]>,
  t: ReturnType<typeof useT>,
): string {
  return origin.kind === "watcher"
    ? t("prompt.watcher", { watcher: origin.watcher })
    : t("prompt.fromTask", { title: origin.title });
}

/** Why a dropped message wasn't sent, in the composer's words. */
function droppedKey(
  reason: string | undefined,
):
  | "composer.droppedStopped"
  | "composer.droppedNotStarted"
  | "composer.droppedFailed" {
  if (reason === "run_cancelled") return "composer.droppedStopped";
  if (notStarted(reason)) return "composer.droppedNotStarted";
  return "composer.droppedFailed";
}

/** Where the message goes in its sentence; no message holds it. */
const PLACE = "\u0000";

/**
 * A waiting message in its sentence, its own words apart: they keep room beside a long lead-in, or get lines of their
 * own below it (WEB-E2E-177).
 */
function WaitingText({
  text,
  say,
}: {
  text: string;
  say: (text: string) => string;
}) {
  const [before, after] = say(PLACE).split(PLACE);
  return (
    <span className="composer-queued-line">
      {before}
      <span className="composer-queued-text">{text}</span>
      {after}
    </span>
  );
}

export function Composer({
  run,
  sandbox,
  queue = null,
  teamWait,
  sending,
  cancelling,
  onSend,
  onStop,
  stopHint = null,
  value,
  onChange,
  initial = false,
  disabledReason,
  focusOnArrival = false,
  onArrived,
  canSend = true,
  attachments,
  more,
  chips,
  held,
  notice = null,
  keyHint = false,
  ended = false,
  filesAlone = true,
  filesLost,
}: Props) {
  const [localDraft, setLocalDraft] = useState("");
  const draft = value ?? localDraft;
  const heldList = useNewestInView(held?.held ?? NONE, held?.me ?? null);
  const setDraft = onChange ?? setLocalDraft;
  // A touch keyboard has no Shift+Enter: the hint is for keyboards only (a screen review before 17.0, WEB-U-154).
  const coarse = useCoarsePointer();
  const hint = !coarse;
  // One row at rest; two lines while New task's placeholder carries the keyboard hint, so it shows whole (§7 Composer).
  const lines = keyHint && hint ? 2 : 1;
  const input = useComposerSize(draft, initial, lines);
  const submitting = useRef(false);
  const helpId = useId();
  const noticeId = useId();
  const t = useT();
  const active = !sending && run.status === "running" && !ended;
  // With held messages, a working agent doesn't lock the box: the gateway holds a message until the run ends.
  const holds = Boolean(held) && active;
  const reason =
    disabledReason ??
    (holds || ended
      ? null
      : composerReason(run, sandbox, sending, t, queue, teamWait));
  const attachable = attachments && !sending && reason === null;
  const drop = useDrop(attachable ? attachments.add : null);
  // A screenshot or a file pasted anywhere in the card attaches as a dropped one does; text pastes as text.
  const paste = usePaste(attachable ? attachments.add : null);
  const waiting = attachments?.uploading
    ? t("attach.waiting")
    : attachments?.failed
      ? t("attach.removeFailed")
      : null;
  const label = t(
    active ? "composer.stop" : sending ? "composer.sending" : "composer.send",
  );
  // Send and Stop are one button that becomes unavailable while a stop is sent and when the box is empty again after it.
  // While it has the keyboard's focus it says so (aria-disabled) instead of a native disabled, which would drop the
  // focus to the page (WEB-U-273); Button refuses its activation while loading, and send() checks the rest.
  const { focused, onFocusChange: sendFocus } = useKeptFocus();
  // The box, likewise, while a message it sent is sent and while it waits for anything else (queued for a slot,
  // starting, a run with no held messages): a focused box stays focusable, read-only and says it's unavailable (and
  // looks it), its reason its description, so the person types on once it takes text again (WEB-U-579; the owner's rule:
  // keep the focus unless the person moves away, decided for every waiting state on 15 Dec 2026). Not focused, it is
  // disabled as before.
  // Arriving from New task with its focus (focusOnArrival), the box holds the focused form (read-only, aria-disabled)
  // until its effect has run, so a waiting box isn't natively disabled before it can take the focus. The effect gives
  // the focus only if nothing has it then, so anything the person focused meanwhile wins, and reports the arrival used
  // (onArrived), after which the box follows its own focus as before.
  const [typing, setTyping] = useState(false);
  const keeps = (sending || reason !== null) && (typing || focusOnArrival);
  // A kept-focus control that went with the focus (a chip once the message is sent, Send now once the run stops) hands
  // it to the box (WEB-U-273): the box takes its kept form first, since it may still wait (the message not yet in the
  // transcript, the next turn starting), then the focus after that render. Not on a touch screen, where a focused box
  // opens the keyboard over the transcript after a tap.
  const [handed, setHanded] = useState(0);
  const handToBox = useCallback(() => {
    if (coarse) return;
    setTyping(true);
    setHanded((count) => count + 1);
  }, [coarse]);
  useLayoutEffect(() => {
    if (handed) input.current?.focus();
  }, [handed, input]);
  useEffect(() => {
    if (!focusOnArrival) return;
    if (focusFree()) input.current?.focus();
    onArrived?.();
  }, [focusOnArrival, onArrived, input]);
  const stopHintId = useId();
  // Files alone are a message (WEB-U-566): with a file attached and nothing typed, Send carries a standard line in the
  // person's language, since a message's text can't be empty (the protocol's rule, openapi `Message.text`). The line
  // is the same for one file and for several, so a New task retry after the files changed is still the same message.
  // Not where the box answers something that takes no files (`filesAlone` false): there Send still needs words.
  const files = filesAlone ? (attachments?.items.length ?? 0) : 0;
  const sendable = draft.trim() !== "" || files > 0;
  const blocked = active
    ? cancelling
    : reason !== null || waiting !== null || !canSend || !sendable;
  // The disc's tip: Stop's reach, Sending, how to send, or what Send waits for (§5b: a disabled control says why).
  const tip = active
    ? (stopHint ?? label)
    : sending
      ? label
      : sendable
        ? t("composer.sendTip")
        : t(
            attachable && filesAlone
              ? "composer.sendEmptyOrFileTip"
              : "composer.sendEmptyTip",
          );
  async function send() {
    if (
      reason ||
      waiting ||
      sending ||
      !canSend ||
      submitting.current ||
      !sendable
    )
      return;
    submitting.current = true;
    setDraft("");
    try {
      const text = draft.trim() ? draft : t("composer.filesOnly");
      if (!(await onSend(text))) setDraft(draft);
    } finally {
      submitting.current = false;
    }
  }
  return (
    <ComposerHandoff.Provider value={handToBox}>
      <form
        method="post"
        className="composer"
        aria-label={t("composer.region")}
        data-dragging={drop.dragging || undefined}
        {...drop.handlers}
        {...paste}
        // The person means to send: the turns' renderers start loading, so a new task's first turn renders at once
        // (WEB-U-473); a task with turns has them already.
        onFocusCapture={warmTurns}
        onPointerDownCapture={warmTurns}
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <div className="composer-card">
          {drop.dragging && (
            <p className="composer-drop type-body-strong">{t("attach.drop")}</p>
          )}
          {filesLost}
          {chips}
          {attachments && (
            <AttachmentChips
              items={attachments.items}
              onRemove={attachments.remove}
              disabled={sending}
              onGone={handToBox}
              limit={attachments.limit}
            />
          )}
          {held && (held.held.length > 0 || held.dropped.length > 0) && (
            <ul
              ref={heldList}
              className="composer-held"
              aria-label={t("composer.heldList")}
            >
              {held.held.map((message) => (
                <li key={message.id} className="type-small composer-queued">
                  {message.origin ? (
                    <span>
                      {t("composer.queuedOrigin", {
                        from: originLabel(message.origin, t),
                      })}
                    </span>
                  ) : (
                    <WaitingText
                      text={message.text}
                      say={(text) => {
                        const mine = message.author.id === held.me;
                        const author = message.author.email;
                        if (held.line && !held.untilHandBack)
                          return held.line(text, mine ? null : author);
                        return mine
                          ? t(
                              held.untilHandBack
                                ? "composer.queuedSendHandBack"
                                : "composer.queuedSend",
                              { text },
                            )
                          : t(
                              held.untilHandBack
                                ? "composer.queuedSendByHandBack"
                                : "composer.queuedSendBy",
                              { author, text },
                            );
                      }}
                    />
                  )}
                  <div className="composer-queued-actions">
                    {/* Send now (WEB-U-563): the run stops and every waiting message goes out as the next turn. */}
                    {held.onSendNow &&
                      active &&
                      !held.untilHandBack &&
                      held.canCancel(message) && (
                        <SendNow
                          cancelling={cancelling}
                          onSendNow={held.onSendNow}
                          onGone={handToBox}
                        />
                      )}
                    {held.canCancel(message) && (
                      <RowAction
                        onGone={handToBox}
                        onClick={() => held.onCancel(message.id)}
                      >
                        {t("common.cancel")}
                      </RowAction>
                    )}
                  </div>
                </li>
              ))}
              {held.dropped.map((message) => (
                <li key={message.id} className="type-small composer-queued">
                  {message.origin ? (
                    <span>
                      {t("composer.droppedOrigin", {
                        from: originLabel(message.origin, t),
                      })}
                    </span>
                  ) : (
                    <WaitingText
                      text={message.text}
                      say={(text) => t(droppedKey(message.reason), { text })}
                    />
                  )}
                  <div className="composer-queued-actions">
                    {/* A turn no person typed is never sent again as the person's message. */}
                    {!message.origin && (
                      <RowAction
                        onGone={handToBox}
                        onClick={() => held.onSendAgain(message)}
                      >
                        {t("composer.sendAgain")}
                      </RowAction>
                    )}
                    {held.canCancel(message) && (
                      <RowAction
                        onGone={handToBox}
                        onClick={() => held.onCancel(message.id)}
                      >
                        {t("composer.dismiss")}
                      </RowAction>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          )}
          {/* One row (§7 Composer): + at its start, the text, then what sends or stops at its end. */}
          <div className="composer-row">
            {attachments && (
              <AttachButton
                onFiles={attachments.add}
                disabled={!attachable}
                limit={attachments.limit}
                more={more}
              />
            )}
            <Textarea
              ref={input}
              className="composer-input"
              label={t("composer.message")}
              labelHidden
              rows={lines}
              maxLength={maximumCharacters}
              placeholder={
                t(
                  initial
                    ? "composer.placeholderNew"
                    : "composer.placeholderReply",
                ) + (keyHint && hint ? `\n${t("composer.hint")}` : "")
              }
              value={draft}
              disabled={(sending || reason !== null) && !keeps}
              readOnly={keeps}
              aria-disabled={keeps ? true : undefined}
              onFocus={() => setTyping(true)}
              // The window losing the focus isn't the person moving away: the box gets it back when they return.
              onBlur={() => {
                if (document.hasFocus()) setTyping(false);
              }}
              aria-describedby={
                [notice ? noticeId : null, reason ? helpId : null]
                  .filter(Boolean)
                  .join(" ") || undefined
              }
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={(event) => {
                if (
                  event.key === "Enter" &&
                  !event.shiftKey &&
                  !event.nativeEvent.isComposing
                ) {
                  event.preventDefault();
                  void send();
                }
              }}
            />
            {/* The bar's round icon button, as "+" is: filled with ink only while there is something to send. */}
            <IconAction
              className="composer-submit"
              glyph={active ? Square : ArrowUp}
              round
              variant={active ? "secondary" : "primary"}
              type={active ? "button" : "submit"}
              name={label}
              tip={tip}
              describedBy={active && stopHint ? stopHintId : undefined}
              loading={active ? cancelling : sending}
              disabled={blocked && !focused}
              ariaDisabled={blocked && focused}
              fill={
                active ? undefined : blocked && !sending ? "outline" : "ink"
              }
              onFocusChange={sendFocus}
              // Stop acts at once, as in the familiar chat apps: the work so far is kept, so there is nothing to confirm.
              onClick={(event) => {
                if (!active) return;
                // Send and Stop are one button: the second click of a double-click on Send (the browser counts
                // it) never stops the run it just started; any deliberate click does.
                if (event.detail > 1) return;
                void onStop();
              }}
            />
            {active && stopHint && (
              <span id={stopHintId} hidden>
                {stopHint}
              </span>
            )}
          </div>
          {/* While a run goes, on its own line under the row's end, so the text keeps the row (§7 Composer). */}
          {holds && sendable && (
            <Button
              variant="secondary"
              type="button"
              className="composer-queue"
              onClick={() => {
                // The button goes once the box is empty: the focus goes back to the box, not to the page (WEB-U-579).
                input.current?.focus();
                void send();
              }}
            >
              {t("composer.sendAfter")}
            </Button>
          )}
          {reason && (
            <p className="type-small muted composer-reason" id={helpId}>
              {reason}
            </p>
          )}
          {!reason && waiting && (
            <p className="type-small muted composer-reason">{waiting}</p>
          )}
          {attachments?.refused ? (
            <p className="type-small composer-reason" role="status">
              {t("attach.tooMany", {
                count: attachments.refused,
                limit: MAX_ATTACHMENTS,
              })}
            </p>
          ) : null}
          {held?.notice && (
            <p className="type-small composer-reason" role="status">
              {held.notice}
            </p>
          )}
        </div>
        {/* §13b: under the card, every time: a fact about who reads, not a hint about keys. */}
        {notice && (
          <p className="type-small muted composer-notice" id={noticeId}>
            {notice}
          </p>
        )}
      </form>
    </ComposerHandoff.Provider>
  );
}

/** Send now (WEB-U-563): pressed from the keyboard, it keeps the focus while the stop is on its way (WEB-U-273). */
function SendNow({
  cancelling,
  onSendNow,
  onGone,
}: {
  cancelling: boolean;
  onSendNow: () => void;
  onGone: () => void;
}) {
  const t = useT();
  const { focused, onFocusChange } = useKeptFocus();
  const own = useRef<HTMLButtonElement>(null);
  useOnGoneFocused(own, onGone);
  return (
    <Button
      ref={own}
      variant="ghost"
      type="button"
      className="composer-send-now"
      disabled={cancelling && !focused}
      aria-disabled={(cancelling && focused) || undefined}
      onFocus={() => onFocusChange(true)}
      onBlur={() => onFocusChange(false)}
      onClick={() => {
        if (!cancelling) onSendNow();
      }}
    >
      {t("composer.sendNow")}
    </Button>
  );
}

/**
 * A waiting or dropped message's own action (Cancel, Send again, Dismiss): its row goes once it is done, so if it still
 * has the focus then, the composer hands the focus to the message box (WEB-U-586), as Send now's does.
 */
function RowAction({
  onClick,
  onGone,
  children,
}: {
  onClick: () => void;
  onGone: () => void;
  children: ReactNode;
}) {
  const own = useRef<HTMLButtonElement>(null);
  useOnGoneFocused(own, onGone);
  return (
    <Button ref={own} variant="ghost" type="button" onClick={onClick}>
      {children}
    </Button>
  );
}
