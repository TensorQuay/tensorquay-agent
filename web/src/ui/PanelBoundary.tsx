"use client";

import { Component, type ReactNode } from "react";

import { useT } from "../i18n/I18nProvider";

import { Button } from "./Button";
import { forgetFailedParts } from "./part";
import { toastStore } from "./toast-store";

/** The translated fallback a failed panel shows in place of its content. */
export function PanelFailure({ onRetry }: { onRetry: () => void }) {
  const t = useT();
  return (
    <div className="stack">
      <p role="alert">{t("panel.failed")}</p>
      <Button variant="secondary" onClick={onRetry}>
        {t("common.tryAgain")}
      </Button>
    </div>
  );
}

/**
 * Isolates a rendering failure to its panel without exposing untrusted error details. A panel with its own frame gives
 * `fallback`, so its header stays around the failure (WEB-U-253); it gets the retry to offer. `onFailed` hears of the
 * failure. A part whose code couldn't load is asked for again at the next try (part.tsx, WEB-U-618).
 */
export class PanelBoundary extends Component<
  {
    children: ReactNode;
    fallback?: (retry: () => void) => ReactNode;
    onFailed?: () => void;
  },
  { failed: boolean }
> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch() {
    forgetFailedParts();
    this.props.onFailed?.();
  }
  override render() {
    const retry = () => this.setState({ failed: false });
    if (!this.state.failed) return this.props.children;
    return this.props.fallback ? (
      this.props.fallback(retry)
    ) : (
      <PanelFailure onRetry={retry} />
    );
  }
}

/**
 * Around something a press opens (the phone's menu, a dialog). One that can't be shown closes and says so in a notice
 * with Try again: the page stays as it is, what the person typed too (WEB-E2E-181).
 */
export function OpenedBoundary({
  children,
  onClose,
  onRetry,
}: {
  children: ReactNode;
  onClose: () => void;
  /** Opens it again. */
  onRetry: () => void;
}) {
  const t = useT();
  return (
    <PanelBoundary
      onFailed={() => {
        const id = toastStore.push({
          message: t("panel.failed"),
          tone: "info",
          action: {
            label: t("common.tryAgain"),
            onClick: () => {
              toastStore.dismiss(id);
              onRetry();
            },
          },
        });
        onClose();
      }}
    >
      {children}
    </PanelBoundary>
  );
}
