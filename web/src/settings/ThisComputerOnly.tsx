"use client";

import { useT } from "../i18n/I18nProvider";
import { sentenceGap } from "../i18n/sentences";

import { routePlace } from "./route-local";

/** The admin guide's part on the address people on other computers need. */
const HTTPS_GUIDE =
  "https://github.com/TensorQuay/tensorquay-agent/blob/main/docs/admin-guide/README.md#https-for-peoples-browsers";

/**
 * Under a link to send: when its address is this computer's own (a new installation's `http://localhost:8080`), it
 * opens nowhere else, and the person it is for would only see a page that doesn't load (WEB-U-788). A new installation
 * listens on this computer only, so no other address would do either: the guide says what to set up.
 */
export function ThisComputerOnly({ link }: { link: string }) {
  const t = useT();
  if (routePlace(link) !== "this_computer") return null;
  return (
    <p className="type-small">
      {t("users.linkThisComputer")}
      {sentenceGap(t.locale)}
      <a href={HTTPS_GUIDE} target="_blank" rel="noopener noreferrer">
        {t("users.linkHttpsHelp")}
      </a>
    </p>
  );
}
