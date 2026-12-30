"use client";

import { useQuery } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { RelativeTime } from "../conversations/RelativeTime";
import { useT } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/translate";
import type { FileChange } from "../protocol/generated/api";
import { MenuButton } from "../ui/MenuButton";
import { RetryButton } from "../ui/RetryButton";
import { Skeleton } from "../ui/Skeleton";

import { ChangeRow } from "./ChangeRow";
import { DiffView } from "./DiffView";
import "./changes-catalogue";
import { filesRetry, waitingForSlot } from "./file-errors";
import { mayLoadLater } from "./file-failure";
import { previewKind } from "./file-kind";
import { isResting, pressFor, readFor } from "./page-asks";
import { RestingFiles } from "./RestingFiles";
import { SlotWait } from "./SlotWait";
import { useOpened } from "./use-opened";

/** A run by its message's first line and when it started. */
export type RunChoice = { id: string; label: string; startedAt: string | null };

/** The files runs of this task changed: the latest run by default, any earlier one on request. */
export function ChangesView({
  conversationId,
  runs,
  running,
  refresh,
  onOpenFile,
}: {
  conversationId: string;
  /** In order; the last is the latest run. */
  runs: readonly RunChoice[];
  running: boolean;
  /** The panel's button that reads it all again, at the first row's end. */
  refresh?: ReactNode;
  /** Shows a file as what it is in the Files tab: a created file, or a changed image. */
  onOpenFile?: (path: string) => void;
}) {
  const t = useT();
  // A picked run holds until a newer run starts; then the view follows the latest again.
  const [picked, setPicked] = useState<{ run: string; latest: string } | null>(
    null,
  );
  // An open diff belongs to the run it was opened in; when the view moves to another run it shows that run's list.
  const [file, setFile] = useState<{ run: string; change: FileChange } | null>(
    null,
  );
  const latest = runs.at(-1)?.id ?? null;
  const run =
    picked &&
    picked.latest === latest &&
    runs.some((choice) => choice.id === picked.run)
      ? picked.run
      : latest;
  if (!run)
    return (
      <div className="files-row">
        <p className="type-small muted">{t("changes.noRuns")}</p>
        {refresh}
      </div>
    );
  return (
    <div className="changes-view stack">
      <div className="changes-picker files-row">
        {/* A run is named by its first message: one line each, and Latest on the button only (WEB-E2E-097). */}
        <MenuButton
          label={t("changes.run")}
          oneLine
          rowDecorations={false}
          value={run}
          onChange={(value) => {
            setPicked({ run: value, latest: latest ?? "" });
            setFile(null);
          }}
          options={[...runs].reverse().map((choice) => ({
            id: choice.id,
            label: choice.label,
            detail: choice.startedAt ? (
              <span className="type-small muted">
                <RelativeTime value={choice.startedAt} />
              </span>
            ) : undefined,
            decoration:
              choice.id === latest ? (
                <span className="status-pill type-small" data-tone="info">
                  {t("changes.latestBadge")}
                </span>
              ) : undefined,
          }))}
        />
        {refresh}
      </div>
      {file?.run === run ? (
        <DiffView
          conversationId={conversationId}
          run={run}
          change={file.change}
          onBack={() => setFile(null)}
        />
      ) : (
        <ChangeList
          conversationId={conversationId}
          run={run}
          running={running && run === latest}
          onOpen={(change) =>
            onOpenFile && opensAsFile(change)
              ? onOpenFile(change.path)
              : setFile({ run, change })
          }
        />
      )}
    </div>
  );
}

/**
 * A file the run created, or an image it changed, is shown as what it is; a diff of lines helps only for
 * text it edited.
 */
export const opensAsFile = (change: FileChange) =>
  change.status === "added" ||
  (change.status === "modified" && previewKind(change.path) === "image");

const REFUSALS: Readonly<Record<string, MessageKey>> = {
  changes_unavailable: "changes.unavailable",
  not_found: "changes.unavailable",
  files_unavailable: "files.unavailable",
  busy: "files.busy",
  forbidden: "files.noAccess",
  workspace_editor_needed: "files.needsEditor",
};

function ChangeList({
  conversationId,
  run,
  running,
  onOpen,
}: {
  conversationId: string;
  run: string;
  running: boolean;
  onOpen: (change: FileChange) => void;
}) {
  const t = useT();
  const queryKey = ["changes", conversationId, run];
  useOpened(queryKey);
  const changes = useQuery({
    queryKey,
    queryFn: ({ signal }) =>
      readFor(queryKey, signal, (ifAwake) =>
        api.runChanges(conversationId, run, signal, ifAwake),
      ),
    ...filesRetry,
  });
  if (changes.isPending)
    return waitingForSlot(changes.failureReason) ? (
      <SlotWait />
    ) : (
      <Skeleton label={t("changes.loading")} />
    );
  const read = () => {
    pressFor(queryKey);
    void changes.refetch();
  };
  // What is here stays while the task rests; a read that failed says so.
  if (isResting(changes.error) && !changes.data)
    return <RestingFiles onShow={read} />;
  if (!changes.data || (changes.isError && !isResting(changes.error))) {
    const code = changes.error instanceof ApiError ? changes.error.code : "";
    const key = REFUSALS[code];
    return (
      <div className="files-state stack">
        <p className="type-small muted">{t(key ?? "changes.failed")}</p>
        {(!key || mayLoadLater(key)) && <RetryButton onRetry={read} />}
      </div>
    );
  }
  const { files, truncated } = changes.data;
  return (
    <>
      {(running || changes.data.running) && (
        <p className="type-small muted">{t("changes.running")}</p>
      )}
      {files.length === 0 ? (
        // With files left out it isn't known: the line below says so instead (WEB-U-871).
        !truncated && (
          <p className="type-small muted files-state">{t("changes.none")}</p>
        )
      ) : (
        <ul className="file-list" aria-label={t("changes.list")}>
          {files.map((file) => (
            <ChangeRow
              key={file.path}
              change={file}
              onOpen={() => onOpen(file)}
            />
          ))}
        </ul>
      )}
      {truncated && (
        <p className="type-small muted">{t("changes.truncated")}</p>
      )}
      <p className="type-small muted">{t("changes.uploadsNote")}</p>
    </>
  );
}
