"use client";

import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";
import type { ResetNotice as Notice, User } from "../protocol/generated/api";
import { Button } from "../ui/Button";
import { ErrorMessage } from "../ui/ErrorMessage";

import { settingsApi } from "./requests";

/**
 * After a password reset with a link (ADR-0043): no email is sent, so the account page says who made the link and
 * when. The gateway keeps it until the person dismisses it, so a new browser says it too (GW-I-440).
 */
export function ResetNotice({ notice }: { notice: Notice }) {
  const t = useT();
  const cache = useQueryClient();
  const dismiss = useRequest();
  // Gone at once, whether or not the page that shows it reads the session again.
  const [gone, setGone] = useState(false);
  const date = new Intl.DateTimeFormat(t.locale, { dateStyle: "long" }).format(
    new Date(notice.used_at),
  );
  async function dismissed() {
    const result = await dismiss.run(() => settingsApi.dismissResetNotice());
    if (!result.ok) return;
    setGone(true);
    cache.setQueryData<User>(["session"], (me) => {
      if (!me) return me;
      const rest = { ...me };
      delete rest.reset_notice;
      return rest;
    });
  }
  if (gone) return null;
  return (
    <div className="stack">
      <p role="status">
        {notice.maker_email === null
          ? t("accountPage.resetNoticeHost", { date })
          : t("accountPage.resetNotice", { maker: notice.maker_email, date })}
      </p>
      <ErrorMessage error={dismiss.error} />
      <div>
        <Button
          variant="secondary"
          loading={dismiss.pending}
          onClick={() => {
            void dismissed();
          }}
        >
          {t("accountPage.dismiss")}
        </Button>
      </div>
    </div>
  );
}
