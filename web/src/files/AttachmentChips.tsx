"use client";

import { FileText, X } from "lucide-react";
import { useEffect, useRef } from "react";

import { useT } from "../i18n/I18nProvider";
import { formatSize } from "../i18n/message";
import type { MessageKey } from "../i18n/translate";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";
import { useHandOn } from "../ui/use-hand-on";
import { useKeptFocus } from "../ui/use-kept-focus";

import { MAX_FILE_BYTES, type Attachment } from "./use-attachments";

const REFUSALS: Readonly<Record<string, MessageKey>> = {
  too_large: "attach.tooLarge",
  upload_too_large: "attach.tooLarge",
  uploads_full: "attach.full",
  files_unavailable: "attach.unavailable",
};

/** One chip per chosen file: an image's thumbnail, its name, then progress, its size or why it was refused, and a remove button. */
export function AttachmentChips({
  items,
  onRemove,
  disabled = false,
  limit = MAX_FILE_BYTES,
  onGone,
}: {
  items: readonly Attachment[];
  onRemove: (key: string) => void;
  disabled?: boolean;
  /** The per-file limit a refused file was over. */
  limit?: number;
  /**
   * A remove button went while it had the focus (the chips cleared once the message is sent, WEB-U-273), or the person
   * removed the last chip (WEB-U-588): the composer hands the focus to the message box.
   */
  onGone?: (() => void) | undefined;
}) {
  const t = useT();
  if (items.length === 0) return null;
  return (
    <ul className="attachment-chips" aria-label={t("attach.list")}>
      {items.map((item) => {
        const percent =
          item.size > 0 ? Math.round((item.loaded / item.size) * 100) : 0;
        return (
          <li
            className="attachment-chip"
            data-status={item.status}
            key={item.key}
          >
            {item.preview ? (
              // eslint-disable-next-line @next/next/no-img-element -- the person's own image, an object URL; next/image can't serve it
              <img className="attachment-thumbnail" src={item.preview} alt="" />
            ) : (
              <Icon glyph={FileText} size={16} />
            )}
            <span className="attachment-name" title={item.name}>
              {item.name}
            </span>
            {item.status === "uploading" && (
              <span
                className="attachment-progress"
                role="progressbar"
                aria-label={item.name}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={percent}
              >
                <span style={{ inlineSize: `${percent}%` }} />
              </span>
            )}
            {(item.status === "done" || item.status === "held") &&
              !item.adopted && (
                <span className="type-small muted">
                  {formatSize(item.size, t.locale)}
                </span>
              )}
            {item.status === "failed" && (
              <span className="type-small attachment-error">
                {t(REFUSALS[item.error ?? ""] ?? "attach.failed", {
                  size: formatSize(limit, t.locale),
                })}
              </span>
            )}
            <RemoveButton
              name={item.name}
              disabled={disabled}
              onRemove={() => onRemove(item.key)}
              onGone={onGone}
            />
          </li>
        );
      })}
    </ul>
  );
}

/**
 * A chip's remove button: with the keyboard's focus it keeps it while the message is sent (WEB-U-273), and hands it to
 * a neighbour when the person removes its chip (WEB-U-588).
 */
function RemoveButton({
  name,
  disabled,
  onRemove,
  onGone,
}: {
  name: string;
  disabled: boolean;
  onRemove: () => void;
  onGone: (() => void) | undefined;
}) {
  const t = useT();
  const { focused, onFocusChange } = useKeptFocus();
  const own = useRef<HTMLButtonElement>(null);
  // The page's own events: React drops the ones of a focus moved while it updates the page, as a chip that goes does to
  // its neighbour.
  useEffect(() => {
    const node = own.current;
    const focus = () => onFocusChange(true);
    const blur = () => onFocusChange(false);
    node?.addEventListener("focus", focus);
    node?.addEventListener("blur", blur);
    return () => {
      node?.removeEventListener("focus", focus);
      node?.removeEventListener("blur", blur);
    };
  }, [onFocusChange]);
  const pressed = useRef(false);
  // The person removes this chip, or it is cleared with the sent message (WEB-U-588): the next chip's remove button takes
  // the focus, or the previous one's, else the composer (the others are disabled while the message is sent). A chip
  // that goes any other way leaves the focus alone.
  useHandOn(own, {
    list: ".attachment-chips",
    controls: ".attachment-remove",
    fallback: () => onGone?.(),
    active: () => disabled || pressed.current,
  });
  return (
    <Button
      ref={own}
      variant="ghost"
      className="icon-button attachment-remove"
      aria-label={t("attach.remove", { name })}
      title={t("attach.remove", { name })}
      disabled={disabled && !focused}
      aria-disabled={(disabled && focused) || undefined}
      onClick={() => {
        if (disabled) return;
        pressed.current = true;
        onRemove();
      }}
    >
      <Icon glyph={X} size={16} />
    </Button>
  );
}
