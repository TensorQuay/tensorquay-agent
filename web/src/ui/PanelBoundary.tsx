"use client";

import { Component, useEffect, useState, type ReactNode } from "react";

import { codeFileGone } from "../api/code-file";
import { useT } from "../i18n/I18nProvider";

import { Button } from "./Button";
import { forgetFailedParts } from "./part";
import { toastStore } from "./toast-store";

/**
 * The translated fallback a failed panel shows in place of its content. `gone`: why its code failed to load once more
 * after a try. A page left open over an upgrade asks for files the new version no longer has, so trying again can't help:
 * once the server says that the file is gone, the button reloads the page instead (WEB-U-744).
 */
export function PanelFailure({
  onRetry,
  gone = null,
}: {
  onRetry: () => void;
  gone?: Error | null;
}) {
  const t = useT();
  const [reload, setReload] = useState(false);
  useEffect(() => {
    if (!gone) return;
    let left = false;
    void codeFileGone(gone).then((is) => {
      if (!left) setReload(is);
    });
    return () => {
      left = true;
    };
  }, [gone]);
  return (
    <div className="stack">
      <p role="alert">{t("panel.failed")}</p>
      <Button
        variant="secondary"
        onClick={() => {
          if (reload) window.location.reload();
          else onRetry();
        }}
      >
        {t(reload ? "error.reloadPage" : "common.tryAgain")}
      </Button>
    </div>
  );
}

/**
 * Isolates a rendering failure to its panel without exposing untrusted error details. A panel with its own frame gives
 * `fallback`, so its header stays around the failure (WEB-U-253); it gets the retry to offer, and why the part's code may
 * be `gone` (PanelFailure), which `onFailed` hears with the failure too. A part whose code couldn't load is asked for again at the next try (part.tsx, WEB-U-618).
 */
export class PanelBoundary extends Component<
  {
    children: ReactNode;
    fallback?: (retry: () => void, gone: Error | null) => ReactNode;
    onFailed?: (gone: Error | null) => void;
  },
  { failed: boolean; gone: Error | null }
> {
  override state = { failed: false, gone: null as Error | null };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch(error: Error) {
    const gone = forgetFailedParts() ? error : null;
    this.setState({ gone });
    this.props.onFailed?.(gone);
  }
  override render() {
    const retry = () => this.setState({ failed: false });
    if (!this.state.failed) return this.props.children;
    return this.props.fallback ? (
      this.props.fallback(retry, this.state.gone)
    ) : (
      <PanelFailure onRetry={retry} gone={this.state.gone} />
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
      onFailed={(gone) => {
        const say = (reload: boolean) => {
          const id = toastStore.push({
            message: t("panel.failed"),
            tone: "info",
            action: {
              label: t(reload ? "error.reloadPage" : "common.tryAgain"),
              onClick: () => {
                if (reload) {
                  window.location.reload();
                  return;
                }
                toastStore.dismiss(id);
                onRetry();
              },
            },
          });
        };
        if (gone) void codeFileGone(gone).then(say);
        else say(false);
        onClose();
      }}
    >
      {children}
    </PanelBoundary>
  );
}
