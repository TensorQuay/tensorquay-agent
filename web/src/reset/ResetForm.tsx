"use client";

import "../auth/catalogue";
import { useQuery } from "@tanstack/react-query";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError } from "../api/client";
import { useRequest } from "../api/use-request";
import { passwordProblem, type FieldProblem } from "../auth/field-problems";
import { PasswordField } from "../auth/PasswordField";
import { leaveAddress } from "../auth/reset-address";
import { useT } from "../i18n/I18nProvider";
import { APP_NAME } from "../lib/app";
import { BrandLockup } from "../ui/BrandLockup";
import { Button } from "../ui/Button";
import { ErrorMessage } from "../ui/ErrorMessage";
import { Input } from "../ui/Input";
import { Skeleton } from "../ui/Skeleton";

import { acceptPasswordReset, lookupPasswordReset } from "./requests";

const unusable = (error: Error | null) =>
  error instanceof ApiError && error.code === "reset_invalid";
/** The gateway's refusal of the new password itself (GW-I-432): said under the field, never its diagnostic. */
const weak = (error: Error | null) =>
  error instanceof ApiError &&
  error.details.some((problem) => problem.field === "new_password");

type Problems = {
  password?: FieldProblem | "reset.weak" | null;
  confirm?: "reset.mismatch" | null;
};

/**
 * Sets a new password with a one-time reset link an administrator, or the host, made (ADR-0043). The gateway answers
 * every unknown, used, expired or revoked link, and a disabled account's, the same way, so the page has one plain
 * state for all of them. Nobody is signed in by it: the person goes to sign in with the new password.
 */
export function ResetForm({ token }: { token: string }) {
  const t = useT();
  const router = useRouter();
  const request = useRequest();
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  // Each field's problem in the page's words, before anything is sent (WEB-U-355), or the gateway's weak refusal.
  const [problems, setProblems] = useState<Problems>({});
  const person = useQuery({
    queryKey: ["password-reset", token],
    queryFn: ({ signal }) => lookupPasswordReset(token, signal),
    retry: false,
    staleTime: Infinity,
  });
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    const found: Problems = {
      password: passwordProblem(password, true),
      confirm: password === confirm ? null : "reset.mismatch",
    };
    if (found.password) found.confirm = null;
    setProblems(found);
    const first = found.password
      ? "password"
      : found.confirm
        ? "confirm"
        : null;
    if (first) {
      form.querySelector<HTMLInputElement>(`input[name="${first}"]`)?.focus();
      return;
    }
    // Set inside the request when the gateway refuses the password itself.
    const outcome = { weak: false };
    const result = await request.run(async () => {
      try {
        return await acceptPasswordReset(token, password);
      } catch (cause) {
        outcome.weak = weak(cause instanceof Error ? cause : null);
        throw cause;
      }
    });
    if (!result.ok) {
      if (outcome.weak) {
        setProblems({ password: "reset.weak" });
        form.querySelector<HTMLInputElement>('input[name="password"]')?.focus();
      }
      return;
    }
    setPassword("");
    setConfirm("");
    if (request.left()) return;
    if (person.data) leaveAddress(person.data.email);
    router.replace("/login?reset=done");
  }
  const invalid = unusable(person.error) || unusable(request.error);
  // A weak password is said under its field instead, so the form's own message is for everything else.
  const error = weak(request.error) ? null : request.error;
  return (
    <section className="auth-column">
      <title>{t("reset.tab", { product: APP_NAME })}</title>
      {/* The link is in this page's address: no request from the page may carry it on as a referrer. */}
      <meta name="referrer" content="no-referrer" />
      <BrandLockup />
      <header className="stack auth-heading">
        <h1 className="type-display">{t("reset.title")}</h1>
        {person.data && !invalid && (
          <p className="type-small muted">{t("reset.intro")}</p>
        )}
      </header>
      {invalid ? (
        <div className="stack">
          <p>{t("reset.invalid")}</p>
          <p>
            <Link href="/login" className="callout-link">
              {t("join.signIn")}
            </Link>
          </p>
        </div>
      ) : person.isError ? (
        <ErrorMessage error={person.error} />
      ) : !person.data ? (
        <Skeleton label={t("reset.loading")} />
      ) : (
        <form
          method="post"
          noValidate
          onSubmit={(event) => {
            void submit(event);
          }}
        >
          <Input
            label={t("auth.email")}
            type="email"
            name="email"
            autoComplete="username"
            readOnly
            value={person.data.email}
          />
          <PasswordField
            label={t("reset.newPassword")}
            value={password}
            onChange={(value) => {
              setPassword(value);
              setProblems({});
            }}
            error={problems.password ? t(problems.password) : undefined}
            email={person.data.email}
            setup
            disabled={request.pending}
          />
          <Input
            label={t("reset.confirm")}
            type="password"
            name="confirm"
            autoComplete="new-password"
            required
            maxLength={1024}
            disabled={request.pending}
            value={confirm}
            onChange={(event) => {
              setConfirm(event.target.value);
              setProblems((current) => ({ ...current, confirm: null }));
            }}
            {...(problems.confirm ? { error: t(problems.confirm) } : {})}
          />
          <ErrorMessage error={error} />
          <Button type="submit" variant="primary" loading={request.pending}>
            {t("reset.submit")}
          </Button>
        </form>
      )}
    </section>
  );
}
