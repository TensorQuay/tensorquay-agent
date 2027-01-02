"use client";

import { useId } from "react";

import { useT } from "../i18n/I18nProvider";
import type { QueuedMessage } from "../protocol/generated/api";

import { actionFailure, failureSentence } from "./action-failure";
import type { HeldMessages } from "./Composer";
import { NextTry, StartsAgain } from "./NextTry";
import { notStarted } from "./not-started";
import "./turns-catalogue";
import "./waiting-catalogue";
import { firstWords, RowAction } from "./waiting-row";
import {
  bytes,
  MAX_TURN_BYTES,
  SEPARATOR_BYTES,
  WaitingText,
} from "./waiting-text";
import { WaitingLines } from "./WaitingLines";

type Origin = NonNullable<QueuedMessage["origin"]>;

/** The cause of one that waits for room in its full workspace: `cause` in the task's list. */
const NO_ROOM = "workspace_quota";

/**
 * The messages as the turns they go as, by the gateway's rule for turns no person typed (`actions/held.rs`
 * `same_watcher`, GW-U-250): a watcher's wakes that follow each other are one, up to 64 KiB; anything else is its own. One
 * that goes again stands apart from one that doesn't (WEB-U-950).
 */
function rowsOf(messages: readonly QueuedMessage[]): QueuedMessage[][] {
  const rows: QueuedMessage[][] = [];
  let open: string | null = null;
  let cause: string | undefined;
  let again = false;
  let size = 0;
  for (const message of messages) {
    const watcher =
      message.origin?.kind === "watcher" && message.attachments.length === 0
        ? message.origin.watcher
        : null;
    const length = bytes(message.text);
    const row = rows.at(-1);
    if (
      row &&
      watcher !== null &&
      watcher === open &&
      message.cause === cause &&
      Boolean(message.goes_again) === again &&
      size + SEPARATOR_BYTES + length <= MAX_TURN_BYTES
    ) {
      row.push(message);
      size += SEPARATOR_BYTES + length;
    } else {
      rows.push([message]);
      size = length;
    }
    open = watcher;
    cause = message.cause;
    again = Boolean(message.goes_again);
  }
  return rows;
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

/**
 * Under the waiting block, each on its own line: the turns no person typed (a watcher's wakes, another task's message:
 * ADR-0042), with the first words of what they hold, so that Cancel says what it throws away (WEB-U-805, WEB-U-806); then
 * the messages that weren't sent (WEB-U-079). Before them all, when an agent whose runs fail is woken again
 * (WEB-U-811), and a watcher's lines that wait after a failed run (WEB-U-808).
 */
export function WaitingOthers({
  held,
  onGone,
}: {
  held: Pick<
    HeldMessages,
    | "held"
    | "dropped"
    | "canCancel"
    | "untilHandBack"
    | "onCancel"
    | "onSendAgain"
    | "lines"
    | "nextTry"
    | "startsAgain"
  >;
  /** A control that had the focus went with its row: the composer gives the box the focus (WEB-U-586). */
  onGone: () => void;
}) {
  const t = useT();
  /**
   * Drops the row's turns, the newest first, so the row stays itself until its last one goes. The first the gateway has
   * already sent went with the others, and one it couldn't answer for ends it too: the page says which.
   */
  async function drop(row: readonly QueuedMessage[]) {
    for (const { id } of [...row].reverse()) {
      const outcome = await held.onCancel(id);
      if (outcome === "sent" || outcome === "failed") return;
    }
  }
  // As the block above says it of the person's own (WEB-U-749): nothing of when, while the page can't tell.
  const goes =
    held.untilHandBack === null
      ? null
      : held.untilHandBack
        ? "composer.queuedOriginHandBack"
        : "composer.queuedOrigin";
  const mayDrop = (row: readonly QueuedMessage[]) => row.every(held.canCancel);
  return (
    <ul className="composer-others" aria-label={t("composer.heldOthers")}>
      {held.nextTry && <NextTry at={held.nextTry} />}
      {held.startsAgain && (
        <StartsAgain
          since={held.startsAgain.since}
          at={held.startsAgain.next_at}
        />
      )}
      {held.lines && <WaitingLines lines={held.lines} onGone={onGone} />}
      {rowsOf(held.held).map((row) => {
        const [first] = row;
        return (
          first?.origin && (
            <OriginRow
              key={first.id}
              row={row}
              origin={first.origin}
              // Full, its workspace takes it only once there is room (GW-I-691): not when the run ends.
              say={first.cause === NO_ROOM ? null : goes}
              why={
                first.cause === NO_ROOM
                  ? failureSentence(actionFailure(NO_ROOM), t)
                  : null
              }
              action={t("composer.cancelReports", { count: row.length })}
              onDrop={mayDrop(row) ? () => void drop(row) : null}
              onGone={onGone}
            />
          )
        );
      })}
      {rowsOf(held.dropped).map((row) => {
        const [first] = row;
        if (!first) return null;
        // A turn no person typed is never sent again as the person's message.
        if (first.origin)
          return (
            <OriginRow
              key={first.id}
              row={row}
              origin={first.origin}
              // It goes again by itself once an environment starts (WEB-U-950).
              say={
                held.startsAgain &&
                first.origin.kind === "watcher" &&
                first.goes_again
                  ? null
                  : "composer.droppedOrigin"
              }
              why={null}
              action={t("composer.dismiss")}
              onDrop={mayDrop(row) ? () => void drop(row) : null}
              onGone={onGone}
            />
          );
        return (
          <li key={first.id} className="type-small composer-queued">
            <WaitingText
              text={first.text}
              say={(text) => t(droppedKey(first.reason), { text })}
            />
            <div className="composer-queued-actions">
              <RowAction
                onGone={onGone}
                onClick={() => held.onSendAgain(first)}
              >
                {t("composer.sendAgain")}
              </RowAction>
              {mayDrop(row) && (
                <RowAction onGone={onGone} onClick={() => void drop(row)}>
                  {t("composer.dismiss")}
                </RowAction>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}

/** One turn no person typed: whose it is, how many reports it holds, and its first words. */
function OriginRow({
  row,
  origin,
  say,
  why,
  action,
  onDrop,
  onGone,
}: {
  row: readonly QueuedMessage[];
  origin: Origin;
  /** What becomes of it, around whose it is; null: only whose it is. */
  say:
    | "composer.queuedOrigin"
    | "composer.queuedOriginHandBack"
    | "composer.droppedOrigin"
    | null;
  /** What it waits for, and what helps, where that isn't the run. */
  why: string | null;
  action: string;
  onDrop: (() => void) | null;
  onGone: () => void;
}) {
  const t = useT();
  const lineId = useId();
  const whose =
    origin.kind === "watcher"
      ? t("prompt.watcher", { watcher: origin.watcher })
      : t("prompt.fromTask", { title: origin.title });
  const from =
    row.length > 1
      ? t("composer.watcherReports", { from: whose, count: row.length })
      : whose;
  const words = firstWords(row, t);
  return (
    <li className="type-small composer-queued">
      <span className="composer-queued-line" id={lineId}>
        <span className="composer-queued-lead muted">
          {say ? t(say, { from }) : from}
        </span>
        {why && <> {why}</>}
        {/* From outside: plain text, and signs that turn the writing direction end with it. */}
        {words && (
          <>
            {" "}
            <bdi className="composer-queued-text">{words}</bdi>
          </>
        )}
      </span>
      <div className="composer-queued-actions">
        {onDrop && (
          <RowAction describedBy={lineId} onGone={onGone} onClick={onDrop}>
            {action}
          </RowAction>
        )}
      </div>
    </li>
  );
}
