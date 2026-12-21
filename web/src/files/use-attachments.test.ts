import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { MAX_ATTACHMENTS, useAttachments } from "./use-attachments";

// WEB-U-647 (design note waiting-messages): a waiting message put back in the box to edit brings its files, which
// are already in the workspace's uploads: they come back as the box's chips, done, and nothing is uploaded again.
describe("WEB-U-647 the box takes back files it didn't upload", () => {
  it("adopts uploaded files as done chips, by their paths, in order", () => {
    const upload = vi.fn();
    const { result } = renderHook(() => useAttachments("c-1", upload));
    act(() => result.current.adopt(["uploads/notes.txt", "uploads/shot.png"]));
    expect(
      result.current.items.map(({ name, status, path }) => ({
        name,
        status,
        path,
      })),
    ).toEqual([
      { name: "notes.txt", status: "done", path: "uploads/notes.txt" },
      { name: "shot.png", status: "done", path: "uploads/shot.png" },
    ]);
    expect(result.current.paths).toEqual([
      "uploads/notes.txt",
      "uploads/shot.png",
    ]);
    expect(result.current.uploading).toBe(false);
    expect(upload).not.toHaveBeenCalled();
  });

  it("keeps a file once when the box already has it", () => {
    const { result } = renderHook(() => useAttachments("c-1", vi.fn()));
    act(() => result.current.adopt(["uploads/notes.txt"]));
    act(() => result.current.adopt(["uploads/notes.txt", "uploads/b.txt"]));
    expect(result.current.paths).toEqual([
      "uploads/notes.txt",
      "uploads/b.txt",
    ]);
  });

  it("counts adopted files against the limit, and lets them be removed and cleared", () => {
    const { result } = renderHook(() => useAttachments("c-1", vi.fn()));
    act(() =>
      result.current.adopt(
        Array.from(
          { length: MAX_ATTACHMENTS + 2 },
          (_, index) => `uploads/f${index}`,
        ),
      ),
    );
    expect(result.current.items).toHaveLength(MAX_ATTACHMENTS);
    expect(result.current.refused).toBe(2);
    const first = result.current.items[0]!.key;
    act(() => result.current.remove(first));
    expect(result.current.items).toHaveLength(MAX_ATTACHMENTS - 1);
    act(() => result.current.clear());
    expect(result.current.items).toEqual([]);
  });

  it("marks an adopted file's chip as kept, so it doesn't claim a size it doesn't know", () => {
    const { result } = renderHook(() => useAttachments("c-1", vi.fn()));
    act(() => result.current.adopt(["uploads/notes.txt"]));
    expect(result.current.items[0]).toMatchObject({ adopted: true });
  });
});
