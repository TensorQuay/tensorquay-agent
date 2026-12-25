"use client";

import { ArrowUp, Square } from "lucide-react";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
  type ReactNode,
} from "react";

import { AttachButton } from "../files/AttachButton";
import { AttachmentChips } from "../files/AttachmentChips";
import { isSound } from "../files/sound";
import { MAX_ATTACHMENTS, type Attachments } from "../files/use-attachments";
import { useDrop } from "../files/use-drop";
import { usePaste } from "../files/use-paste";
import { useT } from "../i18n/I18nProvider";
import type { QueuedMessage } from "../protocol/generated/api";
import type { SandboxState } from "../protocol/generated/protocol";
import { useTypedEarly } from "../shell/typed-early";
import type { MenuAction } from "../ui/ActionMenu";
import { Button } from "../ui/Button";
import { IconAction } from "../ui/IconAction";
import { Textarea } from "../ui/Textarea";
import { useCoarsePointer } from "../ui/use-coarse-pointer";
import { useKeptFocus, useOnGoneFocused } from "../ui/use-kept-focus";
import { unsent } from "../unsent/boxes";

import { focusFree } from "./carried-focus";
import { ComposerHandoff } from "./composer-handoff";
import { useNewestInView } from "./newest-in-view";
import { notStarted } from "./not-started";
import { composerReason } from "./presentation";
import { warmTurns } from "./turns-loader";
import type { RunStatus, Transcript } from "./types";
import { useComposerSize } from "./use-composer-size";
import type { RemoveOutcome } from "./use-held";
import { warmWaiting } from "./waiting-loader";
import { StopAndSendNowPart, WaitingBlockPart } from "./waiting-part";
import { turnsOf, WaitingText } from "./waiting-text";

// Only a box with a sound file loads what is said about it (WEB-U-770); where that can't load, the file goes all the same.
const SoundLine = lazy(() =>
  import("../files/SoundLine").then(
    ({ SoundLine }) => ({ default: SoundLine }),
    () => ({ default: () => null }),
  ),
);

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
  /**
   * The words for a wait for the workspace: a team's, a turn on the lead's files, null until its layer has loaded
   * (WEB-U-410); or a watching holder's (WEB-U-776). Undefined: the general ones.
   */
  workspaceWait?: string | null | undefined;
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
  /** The model the next message goes to, by its route: whether it hears an attached sound file is said over the text. */
  route?: string | undefined;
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
  /** The task is taken over (ADR-0039 §6): a held message goes when the desktop is handed back, not after a run.
   * Null while the page can't tell yet. */
  untilHandBack?: boolean | null;
  /** A leading lead's page (WEB-U-402): the lead reads a held message at its next check of the team, in these words. */
  line?: ((text: string, author: string | null) => string) | null;
  onCancel: (id: string) => void;
  onSendAgain: (message: QueuedMessage) => void;
  /**
   * Stop and send now: stops the run, and every waiting message goes out as the next turn (none is dropped); answers
   * the run it asked to stop (null when none went) or false when it wasn't done, so the block says once what happened
   * (WEB-U-648).
   */
  onSendNow?: (() => Promise<string | null | false> | void) | null;
  /**
   * How the page saw a run end, from its stream: "Stopped the agent…" only for a run that ended stopped; one that
   * finished or failed first was not stopped (the Product Owner's call of 19 Dec 2026).
   */
  runEnd?: ((run: string) => RunStatus | null | undefined) | null;
  /**
   * Removes a waiting message whose edit is about to be sent, and answers what the gateway did (WEB-U-647): the edit
   * goes only once the first version is removed. Absent, a waiting message can't be edited.
   */
  onReplace?: ((id: string) => Promise<RemoveOutcome>) | null;
};
/**
 * What the composer last said about the waiting messages, under the box (WEB-U-647, WEB-U-648, WEB-U-650): a Stop and
 * send now that was done, for the run it asked to stop (null: none went) and whether an edit stayed in the box; or an
 * edit whose first version had already gone.
 */
type Said =
  | { kind: "now"; run: string | null; editing: boolean; mine: boolean }
  | { kind: "editAlreadySent" };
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

export function Composer({
  run,
  sandbox,
  queue = null,
  workspaceWait,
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
  route,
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
  // The person's waiting messages stand in the waiting block; a turn no person typed keeps its own line (ADR-0042).
  const people = (held?.held ?? NONE).filter((message) => !message.origin);
  const others = (held?.held ?? NONE).filter((message) => message.origin);
  const heldList = useNewestInView(people, held?.me ?? null);
  // Something can wait: the block's code starts loading now, so it shows at once when the person sends (WEB-U-681).
  const canWait =
    run.status === "running" ||
    run.status === "queued" ||
    (held?.held.length ?? 0) > 0;
  useEffect(() => {
    if (canWait) warmWaiting();
  }, [canWait]);
  // The waiting message put in the box to edit: the page's own state, never the gateway's, so a reload, another tab or
  // another device sees it waiting as usual (design note waiting-messages, way (b)).
  const [editing, setEditing] = useState<string | null>(null);
  const [said, setSaid] = useState<Said | null>(null);
  const setDraft = onChange ?? setLocalDraft;
  // A touch keyboard has no Shift+Enter: the hint is for keyboards only (a screen review before 17.0, WEB-U-154).
  const coarse = useCoarsePointer();
  const hint = !coarse;
  // One row at rest; two lines while New task's placeholder carries the keyboard hint, so it shows whole (§7 Composer).
  const lines = keyHint && hint ? 2 : 1;
  const input = useComposerSize(draft, initial, lines);
  // A message typed before the page was live; text the box already has (put back from before) is the state's own.
  useTypedEarly(() => [
    [
      draft ? null : input.current,
      (text) => {
        unsent.early = text;
        setDraft(text);
      },
    ],
  ]);
  const submitting = useRef(false);
  const helpId = useId();
  const noticeId = useId();
  const t = useT();
  const sounds = (attachments?.items ?? [])
    .filter((item) => item.status !== "failed" && isSound(item.name))
    .map((item) => item.name);
  const active = !sending && run.status === "running" && !ended;
  // With held messages, a working agent doesn't lock the box: the gateway holds a message until the run ends.
  const holds = Boolean(held) && active;
  const reason =
    disabledReason ??
    (holds || ended
      ? null
      : composerReason(run, sandbox, sending, t, queue, workspaceWait));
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
  // A kept-focus control that went with the focus (a chip once the message is sent, Stop and send now once the run
  // stops) hands it to the box (WEB-U-273): the box takes its kept form first, since it may still wait (the message not
  // yet in the transcript, the next turn starting), then the focus after that render. Not on a touch screen, where a
  // focused box opens the keyboard over the transcript after a tap.
  const [handed, setHanded] = useState(0);
  const handToBox = useCallback(() => {
    if (coarse) return;
    setTyping(true);
    setHanded((count) => count + 1);
    // setTyping is stable; named because the compiler infers it, so it keeps this memoization.
  }, [coarse, setTyping]);
  useLayoutEffect(() => {
    const box = input.current;
    if (!handed || !box) return;
    box.focus();
    // The caret stays where its person left it; a selection ends at its end, so the next key never replaces part of
    // what is written (WEB-U-658).
    box.setSelectionRange(box.selectionEnd, box.selectionEnd);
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
    setSaid(null);
    try {
      // An edit of a waiting message: its first version is removed first, so the agent never gets both
      // (WEB-U-647). One that went out meanwhile (409) leaves the edit in the box, to send as a new message or
      // leave (WEB-U-650); a remove that failed leaves both as they were, and the page says so.
      if (editing !== null && held?.onReplace) {
        const replaced = await held.onReplace(editing);
        if (replaced === "failed") return;
        setEditing(null);
        if (replaced === "sent") {
          setSaid({ kind: "editAlreadySent" });
          return;
        }
      }
      setDraft("");
      const text = draft.trim() ? draft : t("composer.filesOnly");
      if (!(await onSend(text))) setDraft(draft);
    } finally {
      submitting.current = false;
    }
  }
  // A click on the person's own waiting message puts a copy in the box (after a blank line when it has a draft), and its
  // files as chips; the box takes the focus with the caret at the end. Nothing is asked of the gateway until it is sent.
  const [editFocus, setEditFocus] = useState(0);
  useLayoutEffect(() => {
    if (!editFocus) return;
    const box = input.current;
    if (!box) return;
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
  }, [editFocus, input]);
  function edit(message: QueuedMessage) {
    const kept = draft.trimEnd();
    setDraft(kept ? `${kept}\n\n${message.text}` : message.text);
    if (message.attachments.length > 0) attachments?.adopt(message.attachments);
    setEditing(message.id);
    setSaid(null);
    setEditFocus((count) => count + 1);
  }
  function remove(id: string) {
    // The box keeps an edit of the message removed, as an ordinary draft.
    if (id === editing) setEditing(null);
    setSaid(null);
    held?.onCancel(id);
  }
  // Stop and send now sends the waiting messages as they are: an edit in the box stays there, and the line says so.
  async function stopAndSend() {
    const wasEditing =
      editing !== null && people.some((message) => message.id === editing);
    setSaid(null);
    const run = await held?.onSendNow?.();
    // Not done (false), or a page that answers nothing: no line.
    if (typeof run !== "string" && run !== null) return;
    if (wasEditing) setEditing(null);
    // Only turns no person typed waited: the line doesn't call them the person's messages.
    setSaid({ kind: "now", run, editing: wasEditing, mine: people.length > 0 });
  }
  // Wherever Send now stood before the block: on any waiting turn the person may cancel, a watcher's or another task's
  // waiting alone included (the Product Owner's call of 19 Dec 2026).
  const offerStop =
    Boolean(held?.onSendNow) &&
    active &&
    !held?.untilHandBack &&
    (held?.held ?? NONE).some((message) => held?.canCancel(message));
  // The line after Stop and send now: said once the run's end is known, as it really went.
  const end =
    said?.kind === "now" && said.run ? held?.runEnd?.(said.run) : null;
  const nowLine =
    said?.kind !== "now"
      ? null
      : said.run !== null && end === "cancelled"
        ? t(said.mine ? "composer.stoppedAndSent" : "composer.stoppedTurnsSent")
        : said.run === null || end === "completed" || end === "failed"
          ? t("composer.sentNow")
          : null;
  // The waiting block's props (WEB-U-645 to 648), the same whichever way it is drawn.
  const block: ComponentProps<typeof WaitingBlockPart> | null =
    held && people.length > 0
      ? {
          messages: people,
          turns: turnsOf(held.held),
          me: held.me,
          canCancel: held.canCancel,
          // The person's own, while none is being edited: never another person's words, which would go as theirs
          // (WEB-U-647).
          canEdit: (message) =>
            Boolean(held.onReplace) &&
            editing === null &&
            message.author.id === held.me,
          editing,
          untilHandBack:
            held.untilHandBack === undefined ? false : held.untilHandBack,
          line: held.line ?? null,
          stop: offerStop
            ? { cancelling, onPress: () => void stopAndSend() }
            : null,
          listRef: heldList,
          onEdit: edit,
          onRemove: remove,
          onGone: handToBox,
        }
      : null;
  const stopAlone = {
    cancelling,
    onPress: () => void stopAndSend(),
    onGone: handToBox,
  };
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
          {route && sounds.length > 0 && (
            <Suspense fallback={null}>
              <SoundLine names={sounds} route={route} />
            </Suspense>
          )}
          {/* Off the first load, and one element from its first showing on (waiting-part.tsx, WEB-U-681). */}
          {block && <WaitingBlockPart {...block} />}
          {/* No message of the person's waits, only a turn no person typed: Stop and send now stands on its own. */}
          {held && people.length === 0 && offerStop && (
            <div className="waiting-stop-alone">
              <StopAndSendNowPart {...stopAlone} />
            </div>
          )}
          {held && (others.length > 0 || held.dropped.length > 0) && (
            <ul
              className="composer-others"
              aria-label={t("composer.heldOthers")}
            >
              {/* A turn no person typed goes alone, never joined (held::join `alone`): its own line under the block. */}
              {others.map((message) => (
                <li key={message.id} className="type-small composer-queued">
                  <span>
                    {t("composer.queuedOrigin", {
                      from: originLabel(message.origin!, t),
                    })}
                  </span>
                  <div className="composer-queued-actions">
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
              // The browser puts no text back itself after Back or a reload, as far as it listens (shell/typed-early.ts);
              // what a person left comes back by itself, to them alone (unsent/boxes.ts).
              autoComplete="off"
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
              onChange={(event) => {
                setDraft(event.target.value);
                // An edit the person empties the box of is left: the message just waits, and another can be edited.
                if (!event.target.value.trim()) setEditing(null);
              }}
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
          {said?.kind === "editAlreadySent" && (
            <p className="type-small composer-reason" role="status">
              {t("composer.editAlreadySent")}
            </p>
          )}
          {said?.kind === "now" && nowLine && (
            <p className="type-small composer-reason" role="status">
              {said.editing
                ? `${nowLine} ${t("composer.editStillInBox")}`
                : nowLine}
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

/**
 * A waiting or dropped message's own action (Cancel, Send again, Dismiss): its row goes once it is done, so if it still
 * has the focus then, the composer hands the focus to the message box (WEB-U-586), as Stop and send now's does.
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
