"use client";

import "./catalogue";
import type { ReactNode } from "react";

import { useT } from "../i18n/I18nProvider";

/** Over a message box whose text came back after signing in again: the files attached to it didn't. */
export function FilesLost(): ReactNode {
  const t = useT();
  return (
    <p className="type-small composer-reason" role="status">
      {t("unsent.filesLost")}
    </p>
  );
}
