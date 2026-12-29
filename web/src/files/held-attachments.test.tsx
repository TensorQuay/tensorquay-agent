import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { Upload } from "../protocol/generated/api";
import { conversationId } from "../test/frames";

import { useHeldAttachments } from "./use-held-attachments";

// §3 step 1b: New task has no task yet to upload into. Its files are held, shown as chips, and uploaded to the task
// once it exists, before the first message names them.
describe("WEB-U-020 files held until the task exists", () => {
  it("holds files without uploading, then uploads them in order to the new task and returns their paths", async () => {
    const upload = vi.fn((_id: string, file: File) =>
      Promise.resolve<Upload>({
        name: file.name,
        path: `uploads/${file.name}`,
        size: file.size,
      }),
    );
    const { result } = renderHook(() => useHeldAttachments(upload));
    const a = new File(["a"], "a.csv");
    const b = new File(["bb"], "b.txt");
    act(() => result.current.add([a, b]));
    expect(result.current.items.map((item) => item.status)).toEqual([
      "held",
      "held",
    ]);
    expect(upload).not.toHaveBeenCalled();
    expect(result.current.uploading).toBe(false);
    let paths: string[] | null = null;
    await act(async () => {
      paths = await result.current.uploadHeld(conversationId);
    });
    expect(upload.mock.calls.map(([id, file]) => [id, file.name])).toEqual([
      [conversationId, "a.csv"],
      [conversationId, "b.txt"],
    ]);
    expect(paths).toEqual(["uploads/a.csv", "uploads/b.txt"]);
    expect(result.current.items.map((item) => item.status)).toEqual([
      "done",
      "done",
    ]);
  });

  it("answers null when a held file fails, keeping the others, so the send can be retried", async () => {
    const upload = vi
      .fn((_id: string, file: File) =>
        Promise.resolve<Upload>({
          name: file.name,
          path: `uploads/${file.name}`,
          size: file.size,
        }),
      )
      .mockRejectedValueOnce(new Error("lost"));
    const { result } = renderHook(() => useHeldAttachments(upload));
    act(() => result.current.add([new File(["a"], "a.csv")]));
    let paths: string[] | null = [];
    await act(async () => {
      paths = await result.current.uploadHeld(conversationId);
    });
    expect(paths).toBeNull();
    expect(result.current.items[0]?.status).toBe("failed");
  });
});

// Found by reading on 25 Dec 2026: after a refused first message another task was made, and its message named a file that was
// only in the first one's workspace.
describe("WEB-U-802 held files follow a message to another task", () => {
  const path = (id: string) => `uploads/${id}.csv`;
  async function sentTo(...places: [task: string, workspace: string][]) {
    const upload = vi.fn((id: string, file: File) =>
      Promise.resolve<Upload>({
        name: file.name,
        path: path(id),
        size: file.size,
      }),
    );
    const { result } = renderHook(() => useHeldAttachments(upload));
    act(() => result.current.add([new File(["a"], "a.csv")]));
    const paths: (string[] | null)[] = [];
    for (const [task, workspace] of places)
      await act(async () => {
        paths.push(await result.current.uploadHeld(task, workspace));
      });
    return { paths, uploads: upload.mock.calls.map(([id]) => id) };
  }

  it("goes into the other task's own workspace too", async () => {
    expect(await sentTo(["one", "w1"], ["two", "w2"])).toEqual({
      paths: [[path("one")], [path("two")]],
      uploads: ["one", "two"],
    });
  });

  it("isn't copied twice into a workspace that both tasks work in", async () => {
    expect(await sentTo(["one", "w1"], ["two", "w1"])).toEqual({
      paths: [[path("one")], [path("one")]],
      uploads: ["one"],
    });
  });
});
