"use client";

import { useOutOfReach } from "../api/use-reach";
import { useT } from "../i18n/I18nProvider";

import { Button, type ButtonVariant } from "./Button";

/**
 * Try again for what couldn't be loaded. While no request of the page can get through, it is Reload the page instead,
 * where the person looks (WEB-U-729): the app's notice stands at the page's far end, and trying again can't help then.
 * One button with another word, so the keyboard stays on it.
 */
export function RetryButton({
  onRetry,
  variant = "secondary",
}: {
  onRetry: () => void;
  variant?: ButtonVariant;
}) {
  const t = useT();
  const out = useOutOfReach();
  return (
    <Button
      variant={variant}
      onClick={() => {
        if (out) window.location.reload();
        else onRetry();
      }}
    >
      {t(out ? "error.reloadPage" : "common.tryAgain")}
    </Button>
  );
}
