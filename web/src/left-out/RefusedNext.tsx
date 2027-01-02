import { useT } from "../i18n/I18nProvider";
import type { LeftOutPart } from "../protocol/generated/protocol";
import type { TurnView } from "../transcript/present";

import "./catalogue";
import { listed } from "./just-read";
import { pointOf, typed } from "./points";

/** The advice of a failure whose cause the page doesn't know: going back says more. */
const GENERAL = [
  "fail.gwForbiddenNext",
  "fail.providerNext",
  "summary.failedNext",
] as const;

/**
 * What helps after the provider refused the content (WEB-U-739), in the words of the button beside it: refused again behind
 * a part that was left out, to go further back; the failure's own advice, where its cause is known, as for a conversation
 * that is too long (WEB-U-925); what the agent had just read, as the likely cause; else to change the message, or to leave
 * out one that the person didn't type. It promises nothing: the provider doesn't say which words it minds.
 */
export function RefusedNext({
  turns,
  index,
  out,
  admin,
}: {
  turns: readonly TurnView[];
  index: number;
  out: readonly (LeftOutPart | null)[];
  admin: boolean;
}) {
  const t = useT();
  const point = pointOf(turns, index, out);
  if (point?.further) return t("leftOut.again");
  const { outcome, prompt } = turns[index] ?? {};
  if (outcome?.next && !GENERAL.some((key) => t(key) === outcome.next))
    return admin ? outcome.admin : outcome.next;
  if (!point || !prompt) return null;
  const names = listed(point.read, t("leftOut.output"));
  if (typed(prompt))
    return names ? t("leftOut.justRead", { names }) : t("leftOut.change");
  return names ? t("leftOut.justReadOther", { names }) : t("leftOut.leaveOut");
}
