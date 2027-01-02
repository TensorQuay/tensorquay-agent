import { Undo2 } from "lucide-react";

import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import type { LeftOutPart } from "../protocol/generated/protocol";
import type { TurnView } from "../transcript/present";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";
import { IconAction } from "../ui/IconAction";
import "../transcript/turns-catalogue";

import { helpersSince } from "./decisions";
import type { GoBack } from "./go-back";
import { placeOf, pointOf, short } from "./points";

const WHY: Readonly<
  Record<NonNullable<GoBack["why"]> | "helpers", MessageKey>
> = {
  working: "goBack.working",
  waiting: "goBack.waiting",
  unanswered: "goBack.unanswered",
  helper: "goBack.helper",
  helpers: "goBack.helpers",
};
/**
 * Continue from here, or Go back to before this message, for one turn (WEB-U-755): an icon in its footer, or for the newest
 * refused turn a button with its words, as that is what helps. One that can't be used now stays, and says why.
 */
export function GoBackButton({
  turns,
  index,
  out,
  goBack,
  whole = false,
}: {
  turns: readonly TurnView[];
  index: number;
  out: readonly (LeftOutPart | null)[];
  goBack: GoBack;
  whole?: boolean;
}) {
  const t = useT();
  const place = placeOf(turns, index, out);
  if (!place) return null;
  const blocked =
    goBack.why ??
    (!goBack.teamEnded && helpersSince(turns, place.first) ? "helpers" : null);
  const why = blocked && t(WHY[blocked]);
  const action = t(
    place.further
      ? "goBack.further"
      : place.before
        ? "goBack.before"
        : "goBack.from",
  );
  const text = turns[index]?.prompt?.text ?? "";
  const named = t("goBack.named", { action, text: short(text) });
  const name = why ? t("goBack.blocked", { named, why }) : named;
  const press = () => {
    const point = why ? null : pointOf(turns, index, out);
    if (point) goBack.ask(point);
  };
  return whole ? (
    <Button
      variant="secondary"
      aria-label={name}
      aria-disabled={why !== null || undefined}
      title={why ?? undefined}
      onClick={press}
    >
      <Icon glyph={Undo2} />
      {action}
    </Button>
  ) : (
    <IconAction
      glyph={Undo2}
      name={name}
      tip={why ?? action}
      ariaDisabled={why !== null}
      onClick={press}
    />
  );
}
