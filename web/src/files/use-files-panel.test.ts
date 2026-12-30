import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { FILES_TOGGLE_ID, useFilesPanel } from "./use-files-panel";

// A finished turn's Open shows a file in the files panel, on its Files tab, as a new request each time.
describe("WEB-U-022 the files panel opened on a file", () => {
  it("opens the panel on the Files tab with the file as a new request each time", () => {
    const { result } = renderHook(() => useFilesPanel(false));
    act(() => result.current.show("changes"));
    expect(result.current.tab).toBe("changes");
    act(() => result.current.showFile("notes/brief.md"));
    expect(result.current.open).toBe(true);
    expect(result.current.tab).toBe("files");
    expect(result.current.target).toEqual({
      path: "notes/brief.md",
      request: 1,
    });
    act(() => result.current.showFile("notes/brief.md"));
    expect(result.current.target?.request).toBe(2);
  });
});

// WEB-U-083: whoever asks, the panel opens a workspace path; a path outside the workspace is marked, never opened.
describe("WEB-U-083 the files panel reads a path as a workspace path", () => {
  it("opens /workspace/… as the workspace's own file", () => {
    const { result } = renderHook(() => useFilesPanel(false));
    act(() => result.current.showFile("/workspace//notes/brief.md"));
    expect(result.current.target).toEqual({
      path: "notes/brief.md",
      request: 1,
    });
  });

  it("marks a path outside the workspace instead of opening it", () => {
    const { result } = renderHook(() => useFilesPanel(false));
    act(() => result.current.showFile("/etc/motd"));
    expect(result.current.open).toBe(true);
    expect(result.current.target).toEqual({
      path: "/etc/motd",
      request: 1,
      outside: true,
    });
  });
});

// WEB-U-767: a picture in an answer opens wide, and closing the panel returns to it.
describe("WEB-U-767 the files panel opened from an answer's file", () => {
  afterEach(() => document.body.replaceChildren());
  const button = (id: string) => {
    const made = document.createElement("button");
    made.id = id;
    document.body.append(made);
    return made;
  };

  it("carries whether the file opens wide", () => {
    const { result } = renderHook(() => useFilesPanel(true));
    act(() => result.current.showFile("chart.png", { wide: true }));
    expect(result.current.target).toEqual({
      path: "chart.png",
      request: 1,
      wide: true,
    });
    act(() => result.current.showFile("report.pdf", { wide: false }));
    expect(result.current.target).toEqual({
      path: "report.pdf",
      request: 2,
      wide: false,
    });
  });

  it("gives the focus back to the file that was pressed, or to the toggle once that is gone", () => {
    const toggle = button(FILES_TOGGLE_ID);
    const picture = button("picture");
    const { result } = renderHook(() => useFilesPanel(false));
    picture.focus();
    act(() => result.current.showFile("chart.png", { wide: true }));
    toggle.focus();
    act(() => result.current.close());
    expect(picture).toHaveFocus();
    act(() => result.current.showFile("chart.png", { wide: true }));
    picture.remove();
    act(() => result.current.close());
    expect(toggle).toHaveFocus();
  });

  it("keeps the toggle for every other way in, also after a file was opened so", () => {
    const toggle = button(FILES_TOGGLE_ID);
    const picture = button("picture");
    const { result } = renderHook(() => useFilesPanel(false));
    picture.focus();
    act(() => result.current.showFile("chart.png", { wide: true }));
    act(() => result.current.close());
    act(() => result.current.showFile("notes/brief.md"));
    act(() => result.current.close());
    expect(toggle).toHaveFocus();
  });
});
