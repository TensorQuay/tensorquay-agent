import Link from "next/link";

import type { ApiError } from "../api/error";
import { useSession } from "../auth/use-session";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";

import { failureSentence, notSentMessage } from "./action-failure";

const CHECK: Readonly<Record<string, MessageKey>> = {
  reasoning: "refuse.modelLevelsNext",
  model: "refuse.modelNameNext",
};

/**
 * Why no task starts with this model (GW-I-600). An administrator reads which setting to check, with a way straight to the
 * model; everybody else what the message says: choose another one, or ask an administrator.
 */
export function ModelRefusal({
  error,
  message,
}: {
  error: ApiError;
  message: string | undefined;
}) {
  const t = useT();
  const admin = useSession(false).data?.role === "admin";
  // The model's name, which may have dots of its own, then its setting.
  const at = error.details[0]?.field ?? "";
  const dot = at.lastIndexOf(".");
  if (!admin || dot < 1) return notSentMessage(message, t);
  const model = at.slice(0, dot);
  const next = CHECK[at.slice(dot + 1)] ?? "refuse.modelCheckNext";
  return (
    <>
      {notSentMessage(
        failureSentence({ reason: "refuse.modelSettings", next }, t),
        t,
      )}{" "}
      <Link href={`/settings/models/${encodeURIComponent(model)}`}>
        {t("refuse.modelOpen", { model })}
      </Link>
    </>
  );
}
