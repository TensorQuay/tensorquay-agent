"use client";

import { useT } from "../i18n/I18nProvider";

import "./changes-catalogue";

/** A files read waiting for a free slot, said in words while it asks again by itself (ADR-0030's amendment of 6 Dec 2026). */
export function SlotWait() {
  const t = useT();
  return (
    <p className="type-small muted files-state" role="status">
      {t("files.waitingForSlot")}
    </p>
  );
}
