import Link from "next/link";

import type { ApiError } from "../api/error";
import { useSession } from "../auth/use-session";
import { modelLabels } from "../conversations/model-labels";
import { useModels } from "../conversations/use-models";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";

import { failureSentence, notSentMessage } from "./action-failure";

const CHECK: Readonly<Record<string, MessageKey>> = {
  reasoning: "refuse.modelLevelsNext",
  model: "refuse.modelNameNext",
};

/**
 * Why no task starts with this model (GW-I-600). An administrator reads which setting to check, with a way straight to the
 * model, by the name the pickers give it; everybody else what the message says: choose another one, or ask an
 * administrator. `again` leaves out "Not sent.", which the message's own card says already.
 */
export function ModelRefusal({
  error,
  words,
  again = false,
}: {
  error: ApiError;
  /** What the refusal says to anybody. */
  words: string;
  again?: boolean;
}) {
  const t = useT();
  // As the page has them: a refusal asks for nothing.
  const models = useModels(false).data?.items;
  const admin = useSession(false).data?.role === "admin";
  // The model's name, which may have dots of its own, then its setting.
  const at = error.details[0]?.field ?? "";
  const dot = at.lastIndexOf(".");
  if (!admin || dot < 1) return words;
  const model = at.slice(0, dot);
  const next = CHECK[at.slice(dot + 1)] ?? "refuse.modelCheckNext";
  const why = failureSentence({ reason: "refuse.modelSettings", next }, t);
  const name = (models && modelLabels(models, t).get(model)) ?? model;
  return (
    <>
      {again ? why : notSentMessage(why, t)}{" "}
      <Link href={`/settings/models/${encodeURIComponent(model)}`}>
        {t("refuse.modelOpen", { model: name })}
      </Link>
    </>
  );
}
