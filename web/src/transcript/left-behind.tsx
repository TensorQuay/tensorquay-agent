import Link from "next/link";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { delay } from "../api/transport";
import type { Translate } from "../i18n/translate";
import { toastStore } from "../ui/toast-store";
import { unsent } from "../unsent/boxes";
import { returnText } from "../unsent/restore";

import {
  actionFailure,
  failureSentence,
  notSentMessage,
} from "./action-failure";
import { keptUnstarted } from "./not-started";
import { givenUp, unanswered, unclear, type Unanswered } from "./unanswered";

import "../i18n/deferred-catalogue";

// What else only a refused message needs (WEB-U-877). Nothing that a person's press asks the gateway for belongs here: in a
// tab left open over an upgrade this piece can't load any more.
export { ModelRefusal } from "./ModelRefusal";

const failedWith = (error: unknown, status: number) =>
  error instanceof ApiError && error.status === status;
/** The session is over: the sign-in page says what comes next. */
const signedOut = (error: unknown) =>
  failedWith(error, 401) ||
  /^\/(login|setup|join)(\/|$)/.test(window.location.pathname);

function say(message: string, href: string, t: Translate): void {
  const notice = toastStore.push({
    tone: "error",
    message,
    link: (
      <Link
        className="button"
        data-variant="ghost"
        href={href}
        onClick={() => toastStore.dismiss(notice)}
      >
        <span className="button-label">{t("left.open")}</span>
      </Link>
    ),
  });
}
const page = (task: string) => `/c/${encodeURIComponent(task)}`;

/**
 * A Stop or Stop and send now failed after its person had left the task: they hear it where they are, as the agent may
 * still be at work (WEB-U-625).
 */
export function sayLeft(
  task: string,
  name: "composer.stop" | "composer.stopAndSendNow",
  error: unknown,
  t: Translate,
): void {
  // Nor is a deleted task offered.
  if (!signedOut(error) && !failedWith(error, 404))
    say(t("left.failed", { action: t(name) }), page(task), t);
}

/** Without a clear answer a message is asked for again after these. */
const WAITS_MS = [2000, 8000];

/**
 * A message failed after its person had left (WEB-U-626): asked for again with its key while its fate is unknown, then
 * back in its box, the new task's if there is one, and said where they are. Sign out empties `unanswered`: it all ends.
 */
export async function giveBack(
  key: string,
  one: Unanswered,
  error: unknown,
  again: () => Promise<unknown>,
  t: Translate,
  text: string,
  files: boolean,
  task: string | (() => string | undefined),
): Promise<void> {
  const over = () => unanswered.get(key) !== one;
  const { account } = unsent;
  let last = error;
  for (const wait of WAITS_MS) {
    if (!unclear(last)) break;
    await delay(wait);
    if (over()) return;
    try {
      // Another tab may have signed in as someone else: it would go out as theirs. Its person's session is over.
      if (account && (await api.me()).id !== account)
        throw new ApiError(401, "unauthorized", "Someone else signed in."); // copy-lint: not user copy
      if (over()) return;
      await again();
      return;
    } catch (cause) {
      last = cause;
    }
  }
  if (over()) return;
  // Still unclear: its key stays, so the same text sent from the box is the same message.
  givenUp(key, one, last);
  const id = typeof task === "string" ? task : task();
  // Its task is deleted. Without a task yet it is New task's workspace that is gone.
  if (id && failedWith(last, 404)) return;
  returnText(id ? `task:${id}` : "new", text, files);
  if (signedOut(last)) return;
  if (id && unclear(last))
    say(t("left.failed", { action: t("composer.send") }), page(id), t);
  // It is on its card in the task, which empties the box for it (WEB-U-637): the card's words, true in both places.
  else if (id && last instanceof ApiError && keptUnstarted(last))
    say(
      notSentMessage(failureSentence(actionFailure(last.code), t), t),
      page(id),
      t,
    );
  else say(t("left.refused"), id ? page(id) : "/", t);
}
