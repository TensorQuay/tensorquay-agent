import { ApiError } from "../api/error";
import type { MessageKey } from "../i18n/translate";

// Its words are the panel's own, off a task page's first load (WEB-U-014).
import "./changes-catalogue";

/** What the panel says when the gateway refuses; `gone` names the missing folder or file. */
export function filesFailure(
  error: unknown,
  gone: MessageKey,
): { key: MessageKey; gone: boolean } {
  const code = error instanceof ApiError ? error.code : "";
  if (code === "files_unavailable")
    return { key: "files.unavailable", gone: false };
  if (code === "not_found" || code === "path_invalid")
    return { key: gone, gone: true };
  if (code === "forbidden") return { key: "files.noAccess", gone: false };
  if (code === "workspace_editor_needed")
    return { key: "files.needsEditor", gone: false };
  // A person asked, and its environment is being prepared or didn't start in time (WEB-U-912).
  if (code === "sandbox_not_ready")
    return { key: "files.notReady", gone: false };
  if (code === "busy") return { key: "files.busy", gone: false };
  return { key: "files.failed", gone: false };
}

/** Whether asking again may help: not once the reader has no access, nor where the file or folder is gone. */
export const mayLoadLater = (key: MessageKey) =>
  key === "files.failed" ||
  key === "files.busy" ||
  key === "files.notReady" ||
  key === "files.needsEditor";
