"use client";

import { useId, useState, type FormEvent } from "react";

import { ApiError } from "../api/error";
import { useRequest } from "../api/use-request";
import { passwordProblem, type FieldProblem } from "../auth/field-problems";
import { PasswordField } from "../auth/PasswordField";
import { useT } from "../i18n/I18nProvider";
import type { ResetNotice } from "../protocol/generated/api";
import { Button } from "../ui/Button";
import { ErrorMessage } from "../ui/ErrorMessage";
import { FormRefusal } from "../ui/FormRefusal";

import { settingsApi } from "./requests";

type Field = "current" | "next" | "confirm";
type Problems = Partial<
  Record<
    Field,
    | FieldProblem
    | "accountPassword.mismatch"
    | "accountPassword.incorrect"
    | "accountPassword.weak"
    | "accountPassword.unchanged"
  >
>;

/** The gateway's refusal of one field (GW-I-124), in the page's words; any other error is the form's own message. */
function refused(error: Error | null): Problems | null {
  if (!(error instanceof ApiError)) return null;
  for (const { field, reason } of error.details) {
    if (field === "current_password" && reason === "password_incorrect")
      return { current: "accountPassword.incorrect" };
    if (field === "new_password" && reason === "password_weak")
      return { next: "accountPassword.weak" };
    if (field === "new_password" && reason === "password_unchanged")
      return { next: "accountPassword.unchanged" };
  }
  return null;
}

const NAMES: Record<Field, string> = {
  current: "current-password",
  next: "new-password",
  confirm: "confirm-password",
};

/**
 * The person changes their own password (design password-reset §8): the current one, then the new one twice, with the
 * same rules as everywhere. The gateway ends every other session of theirs and keeps this one. The passwords live only
 * in this form's state, emptied on success and gone with the page; nothing keeps or logs them.
 */
export function ChangePassword({
  email,
  lastReset,
}: {
  email: string;
  /** The latest reset with a link, said here with no dismiss until a newer one (ADR-0043, WEB-U-593). */
  lastReset?: ResetNotice | undefined;
}) {
  const t = useT();
  const titleId = useId();
  const request = useRequest();
  const [values, setValues] = useState<Record<Field, string>>({
    current: "",
    next: "",
    confirm: "",
  });
  const [problems, setProblems] = useState<Problems>({});
  const [done, setDone] = useState(false);
  function change(field: Field, value: string) {
    setValues((current) => ({ ...current, [field]: value }));
    setProblems((current) => ({ ...current, [field]: undefined }));
    setDone(false);
  }
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const found: Problems = {};
    const current = passwordProblem(values.current, false);
    const next = passwordProblem(values.next, true);
    if (current) found.current = current;
    if (next) found.next = next;
    else if (values.next !== values.confirm)
      found.confirm = "accountPassword.mismatch";
    setProblems(found);
    setDone(false);
    // FormRefusal by Change password moves the focus to the first field said to be wrong, here or by the gateway.
    if (Object.keys(found).length > 0) return;
    // Set inside the request when the gateway refuses a field.
    const outcome: { refused: Problems | null } = { refused: null };
    const result = await request.run(async () => {
      try {
        return await settingsApi.changePassword(values.current, values.next);
      } catch (cause) {
        outcome.refused = refused(cause instanceof Error ? cause : null);
        throw cause;
      }
    });
    if (!result.ok) {
      if (outcome.refused) setProblems(outcome.refused);
      return;
    }
    setValues({ current: "", next: "", confirm: "" });
    setDone(true);
  }
  // A refused field is said under it, so the form's own message is for everything else (429, the network).
  const error = refused(request.error) ? null : request.error;
  const said = (field: Field) => {
    const problem = problems[field];
    return problem ? t(problem) : undefined;
  };
  return (
    <section className="stack account-password" aria-labelledby={titleId}>
      <h2 id={titleId} className="type-heading">
        {t("accountPassword.title")}
      </h2>
      {lastReset && <LastReset reset={lastReset} />}
      <form
        method="post"
        noValidate
        className="stack"
        onSubmit={(event) => {
          void submit(event);
        }}
      >
        {/* The account's email for the browser's password manager, which files the new password under it. */}
        <input
          type="email"
          name="username"
          autoComplete="username"
          value={email}
          readOnly
          hidden
        />
        <PasswordField
          label={t("accountPassword.current")}
          name={NAMES.current}
          value={values.current}
          onChange={(value) => change("current", value)}
          error={said("current")}
          email={email}
          setup={false}
          disabled={false}
          readOnly={request.pending}
        />
        <PasswordField
          label={t("accountPassword.new")}
          name={NAMES.next}
          value={values.next}
          onChange={(value) => change("next", value)}
          error={said("next")}
          email={email}
          setup
          disabled={false}
          readOnly={request.pending}
        />
        <PasswordField
          label={t("accountPassword.confirm")}
          name={NAMES.confirm}
          value={values.confirm}
          onChange={(value) => change("confirm", value)}
          error={said("confirm")}
          email={email}
          setup
          checklist={false}
          disabled={false}
          readOnly={request.pending}
        />
        <ErrorMessage error={error} />
        {done && <p role="status">{t("accountPassword.done")}</p>}
        <FormRefusal />
        <div>
          <Button type="submit" variant="primary" loading={request.pending}>
            {t("accountPassword.submit")}
          </Button>
        </div>
      </form>
    </section>
  );
}

/** Who last reset the password and when: whoever used the link can dismiss the notice, but not this (WEB-U-593). */
function LastReset({ reset }: { reset: ResetNotice }) {
  const t = useT();
  const date = new Intl.DateTimeFormat(t.locale, { dateStyle: "long" }).format(
    new Date(reset.used_at),
  );
  return (
    <p className="type-small muted">
      {reset.maker_email === null
        ? t("accountPassword.lastResetServer", { date })
        : t("accountPassword.lastReset", { maker: reset.maker_email, date })}
    </p>
  );
}
