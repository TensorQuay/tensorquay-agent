import { useT } from "../i18n/I18nProvider";

import { actionFailure, failureSentence } from "./action-failure";

/** Above the message box: why this task can't run now, and what to do, until it can again (GW-I-461). */
export function CannotRun({ code }: { code: string | undefined }) {
  const t = useT();
  if (!code) return null;
  const failure = actionFailure(code);
  // The words are still on their way (translate.ts): nothing yet, never a full stop alone.
  if (!t(failure.reason)) return null;
  return (
    <p className="type-small composer-reason" role="status">
      {failureSentence(failure, t)}
    </p>
  );
}
