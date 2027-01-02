import { File, FileText, ImageIcon, Table } from "lucide-react";
import { useContext, useEffect, useRef, useState } from "react";

import { extension, previewKind, type PreviewKind } from "../files/file-kind";
import { MAX_IMAGE_BYTES } from "../files/image-bytes";
import { isAsleep } from "../files/page-asks";
import { usePicture } from "../files/picture-copy";
import { useSight } from "../files/use-near";
import { useQuietFile } from "../files/use-quiet-file";
import { WorkspacePicture } from "../files/workspace-picture";
import { useT } from "../i18n/I18nProvider";
import { formatSize } from "../i18n/message";
import type { MessageKey } from "../i18n/translate";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";

import { AnswerFilesContext, type AnswerFilesValue } from "./answer-files";
import { fileNameOf, isPicture, type ShownFile } from "./place-files";
import "./shown-catalogue";

/** How many files show at once; the rest wait behind a button. */
const AT_ONCE = 4;

const KINDS: Readonly<Record<PreviewKind, MessageKey>> = {
  image: "shown.kindImage",
  document: "shown.kindDocument",
  table: "shown.kindTable",
  page: "shown.kindPage",
  pdf: "shown.kindPdf",
  sheet: "shown.kindSheet",
  text: "shown.kindFile",
};
/** Endings that only a file has, beside those the Files panel previews: a link to a missing one was meant as a file. */
const FILE_ENDINGS =
  /^(txt|rtf|docx?|xls|pptx?|od[tp]|epub|json|xml|ya?ml|log|zip|gz|tar|mp[34]|m4a|wav|ogg|mov|webm)$/;
const readsAsFile = (name: string) =>
  previewKind(name) !== "text" || FILE_ENDINGS.test(extension(name));
const glyphOf = (kind: PreviewKind) =>
  kind === "image"
    ? ImageIcon
    : kind === "sheet" || kind === "table"
      ? Table
      : kind === "text"
        ? File
        : FileText;

/**
 * The files an answer names, in the agent's order (WEB-U-762): a picture as itself, whole, in a frame that has its size
 * before the picture is there; any other file as a card with its kind and size. Each is read only as it nears the screen,
 * and only while that wakes no sandbox.
 */
export function ShownFiles({ files }: { files: readonly ShownFile[] }) {
  const t = useT();
  const context = useContext(AnswerFilesContext);
  const [all, setAll] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  // The button goes with its press: the focus goes on to the first file it brought.
  useEffect(() => {
    if (all)
      list.current?.children[AT_ONCE]?.querySelector<HTMLElement>(
        "button",
      )?.focus();
  }, [all]);
  if (!context) return null;
  const shown = all ? files : files.slice(0, AT_ONCE);
  return (
    <>
      <ul className="shown-files" aria-label={t("shown.list")} ref={list}>
        {shown.map((file) => (
          <Shown
            key={file.path}
            file={file}
            alone={files.length === 1}
            context={context}
          />
        ))}
      </ul>
      {shown.length < files.length && (
        <Button
          variant="secondary"
          className="shown-more"
          onClick={() => setAll(true)}
        >
          {t("shown.more", { count: files.length - shown.length })}
        </Button>
      )}
    </>
  );
}

/** One file: its picture, or the card that says why there is none. */
function Shown({
  file: { path, words, link },
  alone,
  context: { conversationId, onOpenFile, endedAt },
}: {
  file: ShownFile;
  alone: boolean;
  context: AnswerFilesValue;
}) {
  const t = useT();
  const [item, { near, inSight }] = useSight<HTMLLIElement>();
  const [broken, setBroken] = useState<string | null>(null);
  const { file, error, gone } = useQuietFile(conversationId, path, {
    near,
    inSight,
    turn: endedAt ?? "",
  });
  const picture = isPicture(path);
  // Changed since its turn ended: not the file the answer means (WEB-U-764). The gateway cuts the time to its second.
  const changed =
    file !== undefined &&
    endedAt !== null &&
    Date.parse(file.modified_at) > Date.parse(endedAt);
  const wanted = picture && near && file && !changed ? file : undefined;
  const drawing = usePicture(conversationId, path, wanted);
  const name = fileNameOf(path);
  const open = () => onOpenFile(path, { wide: picture });

  const failed =
    error !== null ||
    changed ||
    gone ||
    (file !== undefined && file.size > MAX_IMAGE_BYTES) ||
    drawing.error !== null ||
    (file !== undefined && broken === file.etag);
  if (picture && !failed)
    return (
      <li data-picture="" data-alone={alone || undefined} ref={item}>
        <button
          type="button"
          className="shown-picture"
          aria-label={t("shown.openPicture", { name, words })}
          onClick={open}
        >
          <span className="shown-frame">
            {wanted && drawing.data && (
              <WorkspacePicture
                data={drawing.data}
                path={path}
                // The button says it: the picture alone would be read a second time.
                alt=""
                onError={() => setBroken(wanted.etag)}
              />
            )}
          </span>
          <span className="shown-words type-label muted" title={words}>
            {words}
          </span>
        </button>
      </li>
    );

  // A site's name written as a link, `[example.com](example.com)`: no file, so it stays the words it was (WEB-U-804).
  if (gone && link && !readsAsFile(name)) return <li ref={item}>{words}</li>;

  const kind = previewKind(name);
  const said = gone
    ? t("shown.gone")
    : changed
      ? t("shown.changed")
      : isAsleep(error) || isAsleep(drawing.error)
        ? t("shown.asleep")
        : file
          ? `${t(KINDS[kind])} · ${formatSize(file.size, t.locale)}`
          : t(KINDS[kind]);
  const card = (
    <>
      <Icon glyph={glyphOf(kind)} size={20} />
      <span className="shown-card-words">
        <span className="shown-card-name" title={name}>
          {name}
        </span>
        <span className="type-label muted">{said}</span>
      </span>
    </>
  );
  return (
    <li data-card="" ref={item}>
      {gone ? (
        <div className="shown-card">{card}</div>
      ) : (
        <button
          type="button"
          className="shown-card"
          aria-label={t("shown.openCard", { name, said })}
          onClick={open}
        >
          {card}
        </button>
      )}
    </li>
  );
}
