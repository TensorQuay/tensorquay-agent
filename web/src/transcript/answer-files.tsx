import { createContext, useMemo, type ReactNode } from "react";

/** What an answer needs to show its task's files. */
export type AnswerFilesValue = {
  conversationId: string;
  /** Opens a file in the Files panel; `wide` for a picture, which the narrow panel would hardly show larger. */
  onOpenFile: (path: string, from: { wide: boolean }) => void;
  /** When the answer's turn ended; null while it runs. A file changed later isn't the one the answer means. */
  endedAt: string | null;
};

/** Null wherever no files can be opened (a channel, a document in the panel): an answer there stays words. */
export const AnswerFilesContext = createContext<AnswerFilesValue | null>(null);

/** One turn's answers, which show the files they name (WEB-U-762); without a task or a Files panel they stay words. */
export function AnswerFiles({
  conversationId,
  onOpenFile,
  endedAt,
  children,
}: {
  conversationId?: AnswerFilesValue["conversationId"] | undefined;
  onOpenFile?: AnswerFilesValue["onOpenFile"] | undefined;
  endedAt: AnswerFilesValue["endedAt"];
  children: ReactNode;
}) {
  const value = useMemo(
    () =>
      conversationId !== undefined && onOpenFile
        ? { conversationId, onOpenFile, endedAt }
        : null,
    [conversationId, onOpenFile, endedAt],
  );
  return (
    <AnswerFilesContext.Provider value={value}>
      {children}
    </AnswerFilesContext.Provider>
  );
}
