import { AudioLines, FileText } from "lucide-react";
import { useEffect, useEffectEvent, useState, type ReactNode } from "react";

import { useT } from "../i18n/I18nProvider";
import { Icon } from "../ui/Icon";

import { MAX_IMAGE_BYTES } from "./image-bytes";
import { isAsleep } from "./page-asks";
import { usePicture } from "./picture-copy";
import { isSound } from "./sound";
import { useNear } from "./use-near";
import { useQuietFile } from "./use-quiet-file";
import { WorkspacePicture } from "./workspace-picture";
import "./changes-catalogue";

/** The image types a sent message shows as pictures (WEB-U-464), as the model's image input accepts them. */
const PICTURE = /\.(png|jpe?g|gif|webp)$/i;

/**
 * One sent image, drawn from its bytes as the Files panel draws one. Nothing is read until it nears the screen. Then
 * its size and version are read first, into the cache the panel's preview reads; its bytes only up to the panel's limit,
 * and the page holds only a small copy of them (picture-copy.ts). A file that can't be read, or one over the limit, gives way to the file's chip for
 * good; one whose sandbox sleeps shows the chip only until it is awake or the panel has read it. A picture already
 * drawn stays when a later read of it fails.
 */
function Picture({
  conversationId,
  path,
  alt,
  onBroken,
  chip,
  frame,
}: {
  conversationId: string;
  path: string;
  alt: string;
  onBroken: () => void;
  /** The file as a chip, while its sandbox sleeps. */
  chip: ReactNode;
  /** The list's item around the picture. */
  frame: (picture: ReactNode) => ReactNode;
}) {
  const [waiting, near] = useNear<HTMLSpanElement>();
  // Never what wakes a sleeping sandbox: its chip then stands here, and a press on it does (GW-I-598, WEB-U-765).
  const { file, error } = useQuietFile(conversationId, path, { near });
  const drawing = usePicture(conversationId, path, near ? file : undefined);
  // Only a read that never succeeded: a refresh failing later leaves the picture as it was.
  const failed = (file === undefined ? error : null) ?? drawing.error;
  const asleep = isAsleep(failed);
  const unshown =
    (failed !== null && !asleep) ||
    (file !== undefined && file.size > MAX_IMAGE_BYTES);
  // The latest callback, read when the picture can't be shown, so a parent's re-render never reads the file again.
  const fail = useEffectEvent(() => onBroken());
  useEffect(() => {
    if (unshown) fail();
  }, [unshown]);
  if (asleep) return chip;
  return frame(
    drawing.data ? (
      <WorkspacePicture
        data={drawing.data}
        path={path}
        alt={alt}
        onError={onBroken}
      />
    ) : (
      <span
        ref={waiting}
        className="sent-picture-waiting"
        role="img"
        aria-label={alt}
      />
    ),
  );
}

/**
 * The files a message named, by their name inside uploads/ (WEB-U-464), in one list: pictures first, then the other
 * files' chips. Loaded only for a message that has files, so a task's page without any never pays for it. With a
 * conversation and a Files panel, an image shows as its picture and every file is a button that opens its preview in
 * the panel; without a panel nothing is drawn as a control. A picture that can't be shown falls back to the file's chip.
 */
export function SentAttachments({
  paths,
  conversationId,
  onOpenFile,
}: {
  paths: readonly string[];
  conversationId?: string | undefined;
  onOpenFile?: ((path: string) => void) | undefined;
}) {
  const t = useT();
  const [broken, setBroken] = useState<ReadonlySet<string>>(new Set());
  if (paths.length === 0) return null;
  const name = (path: string) => path.slice(path.lastIndexOf("/") + 1);
  const pictured = (path: string) =>
    conversationId !== undefined && PICTURE.test(path) && !broken.has(path);
  /** A button that opens the file's preview, where the page has a Files panel; nothing otherwise. */
  const opener = (path: string, className: string, children: ReactNode) =>
    onOpenFile ? (
      <button
        type="button"
        className={className}
        aria-label={t("attach.open", { name: name(path) })}
        onClick={() => onOpenFile(path)}
      >
        {children}
      </button>
    ) : null;
  const chip = (path: string) => {
    const label = (
      <>
        <Icon glyph={isSound(path) ? AudioLines : FileText} size={16} />
        <span className="attachment-name" title={name(path)}>
          {name(path)}
        </span>
      </>
    );
    return (
      <li className="attachment-chip" data-status="sent" key={path}>
        {opener(path, "attachment-open", label) ?? label}
      </li>
    );
  };
  return (
    <ul
      className="attachment-chips sent-attachments"
      aria-label={t("attach.list")}
    >
      {conversationId !== undefined &&
        paths
          .filter(pictured)
          .map((path) => (
            <Picture
              key={path}
              conversationId={conversationId}
              path={path}
              alt={name(path)}
              onBroken={() => setBroken((before) => new Set(before).add(path))}
              chip={chip(path)}
              frame={(picture) => (
                <li>
                  {opener(path, "sent-picture", picture) ?? (
                    <span className="sent-picture">{picture}</span>
                  )}
                </li>
              )}
            />
          ))}
      {paths.filter((path) => !pictured(path)).map(chip)}
    </ul>
  );
}
