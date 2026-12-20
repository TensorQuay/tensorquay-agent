"use client";

import { Clock, X } from "lucide-react";
import { useId, useRef, type ReactNode, type Ref } from "react";

import { MAX_ATTACHMENTS } from "../files/use-attachments";
import { useT } from "../i18n/I18nProvider";
import type { QueuedMessage } from "../protocol/generated/api";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";
import { useKeptFocus, useOnGoneFocused } from "../ui/use-kept-focus";

/** One turn's bounds at the gateway (`MAX_USER_MESSAGE_BYTES`, `MAX_ATTACHMENTS`), and the blank line it joins with. */
const MAX_TURN_BYTES = 64 * 1024;
const SEPARATOR_BYTES = 2;
const bytes = (text: string) => new TextEncoder().encode(text).length;

/**
 * How many turns the person's waiting messages go as, by the gateway's join (`actions/held.rs` `join`): in order, texts
 * joined with a blank line up to 64 KiB and files counted once up to 32; one that doesn't fit starts the next turn, and a
 * turn no person typed goes alone, so the messages after it start another.
 */
export function turnsOf(held: readonly QueuedMessage[]): number {
  let turns = 0;
  let open = false;
  let size = 0;
  let files = new Set<string>();
  for (const message of held) {
    if (message.origin) {
      open = false;
      continue;
    }
    const length = bytes(message.text);
    const added = new Set(
      message.attachments.filter((path) => !files.has(path)),
    );
    if (
      open &&
      (size + SEPARATOR_BYTES + length > MAX_TURN_BYTES ||
        files.size + added.size > MAX_ATTACHMENTS)
    )
      open = false;
    if (!open) {
      turns += 1;
      open = true;
      size = length;
      files = new Set(message.attachments);
      continue;
    }
    size += SEPARATOR_BYTES + length;
    for (const path of added) files.add(path);
  }
  return turns;
}

/** Where the message goes in its sentence; no message holds it. */
const PLACE = "\u0000";

/**
 * A waiting message in its sentence, its own words apart: they keep room beside a long lead-in, or get lines of their
 * own below it (WEB-E2E-177).
 */
export function WaitingText({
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

type Props = {
  /** The person's waiting messages (a turn no person typed is not one of them), in the order they go. */
  messages: readonly QueuedMessage[];
  /** How many turns they go as: one, unless one turn's limits split them. */
  turns: number;
  me: string | null;
  canCancel: (message: QueuedMessage) => boolean;
  /** Whether this message can be put back in the box to edit: the person's own, one at a time. */
  canEdit: (message: QueuedMessage) => boolean;
  /** The message in the box being edited, which still waits (WEB-U-647). */
  editing: string | null;
  /** The task is taken over (ADR-0039 §6): they go when the desktop is handed back. */
  untilHandBack: boolean;
  /** A team lead's page (WEB-U-402): its own words for a held message. */
  line: ((text: string, author: string | null) => string) | null;
  /** Stop and send now, while it is offered (WEB-U-648). */
  stop: { cancelling: boolean; onPress: () => void } | null;
  listRef: Ref<HTMLUListElement>;
  onEdit: (message: QueuedMessage) => void;
  onRemove: (id: string) => void;
  /** A control that had the focus went with its row: the composer gives the box the focus (WEB-U-586). */
  onGone: () => void;
};

/**
 * Messages waiting for the agent, as one block over the message box (design note waiting-messages, the Product Owner's
 * approved mock-up of 18 Dec 2026): what waits and that it goes as one message, said once; the messages in the message
 * style, as the agent gets them; one Stop and send now; ✕ removes one; a click puts one back in the box to edit.
 */
export function WaitingBlock({
  messages,
  turns,
  me,
  canCancel,
  canEdit,
  editing,
  untilHandBack,
  line,
  stop,
  listRef,
  onEdit,
  onRemove,
  onGone,
}: Props) {
  const t = useT();
  const titleId = useId();
  // A lead's page says in its own words when the lead reads them; elsewhere the block says when they go.
  const goes = line
    ? null
    : t(
        untilHandBack ? "composer.waitingGoesHandBack" : "composer.waitingGoes",
        { count: turns },
      );
  return (
    <section className="waiting-block" aria-labelledby={titleId}>
      <div className="waiting-grid">
        {/* On a short screen the heading and the list scroll together here; elsewhere it adds no box (WEB-E2E-177). */}
        <div className="waiting-scroll">
          <p className="waiting-head type-small muted">
            <Icon glyph={Clock} size={16} />
            <span>
              <strong id={titleId} className="waiting-title">
                {t("composer.waitingTitle")}
              </strong>
              {goes && ` · ${goes}`}
            </span>
          </p>
          <ul
            ref={listRef}
            className="composer-held"
            aria-label={t("composer.heldList")}
          >
            {messages.map((message) => {
              const mine = message.author.id === me;
              const words: ReactNode =
                line && !untilHandBack ? (
                  <WaitingText
                    text={message.text}
                    say={(text) =>
                      line(text, mine ? null : message.author.email)
                    }
                  />
                ) : mine ? (
                  <span className="composer-queued-text">{message.text}</span>
                ) : (
                  <>
                    <span className="waiting-from type-small muted">
                      {t("composer.waitingFrom", {
                        author: message.author.email,
                      })}
                    </span>{" "}
                    <span className="composer-queued-text">{message.text}</span>
                  </>
                );
              return (
                <li
                  key={message.id}
                  className="waiting-message"
                  data-editing={editing === message.id || undefined}
                >
                  {canEdit(message) ? (
                    <button
                      type="button"
                      className="waiting-edit"
                      aria-label={t("composer.editWaiting", {
                        text: message.text,
                      })}
                      onClick={() => onEdit(message)}
                    >
                      {words}
                    </button>
                  ) : (
                    <div className="waiting-edit">{words}</div>
                  )}
                  {editing === message.id && (
                    <span className="waiting-editing type-small muted">
                      {t("composer.editingWaiting")}
                    </span>
                  )}
                  {canCancel(message) && (
                    <RemoveWaiting
                      text={message.text}
                      onRemove={() => onRemove(message.id)}
                      onGone={onGone}
                    />
                  )}
                </li>
              );
            })}
          </ul>
        </div>
        {stop && (
          <StopAndSendNow
            cancelling={stop.cancelling}
            onPress={stop.onPress}
            onGone={onGone}
          />
        )}
      </div>
    </section>
  );
}

/** ✕ on one waiting message (WEB-U-646): it goes with its row, so a focus it had goes to the box (WEB-U-586). */
function RemoveWaiting({
  text,
  onRemove,
  onGone,
}: {
  text: string;
  onRemove: () => void;
  onGone: () => void;
}) {
  const t = useT();
  const own = useRef<HTMLButtonElement>(null);
  useOnGoneFocused(own, onGone);
  const name = t("composer.removeWaiting", { text });
  return (
    <Button
      ref={own}
      variant="ghost"
      type="button"
      className="icon-button waiting-remove"
      aria-label={name}
      title={name}
      onClick={onRemove}
    >
      <Icon glyph={X} size={16} />
    </Button>
  );
}

/**
 * Stop and send now (WEB-U-563, WEB-U-648): one for the block, saying what it does. Pressed from the keyboard, it keeps
 * the focus while the stop is on its way (WEB-U-273), and hands it to the box when it goes.
 */
export function StopAndSendNow({
  cancelling,
  onPress,
  onGone,
}: {
  cancelling: boolean;
  onPress: () => void;
  onGone: () => void;
}) {
  const t = useT();
  const { focused, onFocusChange } = useKeptFocus();
  const own = useRef<HTMLButtonElement>(null);
  useOnGoneFocused(own, onGone);
  return (
    <Button
      ref={own}
      variant="primary"
      type="button"
      className="waiting-stop composer-send-now"
      disabled={cancelling && !focused}
      aria-disabled={(cancelling && focused) || undefined}
      onFocus={() => onFocusChange(true)}
      onBlur={() => onFocusChange(false)}
      onClick={() => {
        if (!cancelling) onPress();
      }}
    >
      {t("composer.stopAndSendNow")}
    </Button>
  );
}
