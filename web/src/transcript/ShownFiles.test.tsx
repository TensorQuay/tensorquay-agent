import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { conversationId } from "../test/frames";
import { settleLazy } from "../test/lazy";

import { AnswerFiles } from "./answer-files";
import { AssistantMarkdown } from "./AssistantMarkdown";

type Said = {
  size?: number;
  at?: string;
  status?: number;
  code?: string;
  /** The line is gone: no answer comes. */
  lost?: boolean;
};
/** The turn's end; a file changed before it is the one the answer means. */
const ENDED = "2026-12-24T10:00:05.500Z";
const BEFORE = "2026-12-24T10:00:03Z";
const AFTER = "2026-12-24T11:00:00Z";

describe("an answer's files", () => {
  const fetch = vi.fn();
  const open = vi.fn();
  let files: Record<string, Said>;
  let client: QueryClient;
  const asked = (ending: string) =>
    fetch.mock.calls
      .map(([input]) => new URL(String(input), "http://localhost"))
      .filter((url) => url.pathname.endsWith(ending));
  const paths = (ending: string) =>
    asked(ending).map((url) => url.searchParams.get("path"));
  beforeEach(() => {
    files = {};
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    open.mockReset();
    fetch.mockReset();
    fetch.mockImplementation((input: unknown) => {
      const url = new URL(String(input), "http://localhost");
      const path = url.searchParams.get("path") ?? "";
      const said = files[path] ?? { status: 404, code: "not_found" };
      if (said.lost) return Promise.reject(new TypeError("Failed to fetch"));
      if (said.status)
        return Promise.resolve(
          Response.json(
            { error: { code: said.code, message: "No", retryable: false } },
            { status: said.status },
          ),
        );
      return Promise.resolve(
        url.pathname.endsWith("/files/content")
          ? Response.json({
              path,
              size: said.size ?? 4,
              modified_at: said.at ?? BEFORE,
              etag: `"${path}-${said.at ?? BEFORE}"`,
              binary: true,
              truncated: false,
              text: null,
            })
          : new Response(new Uint8Array([137, 80, 78, 71]), { status: 200 }),
      );
    });
    vi.stubGlobal("fetch", fetch);
    Object.assign(URL, {
      createObjectURL: vi.fn(() => "blob:shown/1"),
      revokeObjectURL: vi.fn(),
    });
  });
  afterEach(() => {
    client.clear();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const view = (text: string, endedAt: string | null, writing = false) => (
    <QueryClientProvider client={client}>
      <AnswerFiles
        conversationId={conversationId}
        onOpenFile={open}
        endedAt={endedAt}
      >
        <AssistantMarkdown text={text} caret={writing} />
      </AnswerFiles>
    </QueryClientProvider>
  );
  async function show(text: string, endedAt: string | null = ENDED) {
    const result = render(view(text, endedAt));
    await settleLazy();
    return result;
  }
  const drawn = (container: HTMLElement, count: number) =>
    waitFor(() =>
      expect(container.querySelectorAll(".shown-frame img[src]")).toHaveLength(
        count,
      ),
    );

  it("WEB-U-762 draws a chart; a press opens it wide, as the same file", async () => {
    files["chart.png"] = {};
    const { container } = await show(
      "March was the weakest month.\n\n![Sales by month](chart.png)\n\nThat's all.",
    );
    await drawn(container, 1);
    const button = screen.getByRole("button", {
      name: "Open chart.png: Sales by month",
    });
    expect(button).toHaveTextContent("Sales by month");
    fireEvent.click(button);
    expect(open).toHaveBeenCalledExactlyOnceWith("chart.png", { wide: true });
    // Every read by itself says that it must wake no sandbox.
    for (const url of [...asked("/files/content"), ...asked("/files/download")])
      expect(url.searchParams.get("if_awake")).toBe("true");
  });

  it("WEB-U-762 keeps the picture's frame while its file is read, never a card first", async () => {
    fetch.mockImplementation(() => new Promise(() => {}));
    const { container } = await show("![Sales by month](chart.png)");
    await waitFor(() => expect(asked("/files/content")).toHaveLength(1));
    expect(container.querySelector(".shown-frame")).not.toBeNull();
    expect(container.querySelector(".shown-card")).toBeNull();
  });

  it("WEB-U-762 shows a report and a table as cards with kind and size, and a sentence's file as a link", async () => {
    files["report.pdf"] = { size: 212_000 };
    files["budget.xlsx"] = { size: 18_000 };
    await show(
      "- [Report](report.pdf)\n- [Budget](budget.xlsx)\n\nPage 1 of [the report](report.pdf) is enough.",
    );
    const list = await screen.findByRole("list", {
      name: "Files in this answer",
    });
    const report = await within(list).findByRole("button", {
      name: /^Open report\.pdf\. PDF · 207/,
    });
    expect(
      within(list).getByRole("button", {
        name: /^Open budget\.xlsx\. Spreadsheet · /,
      }),
    ).toBeVisible();
    fireEvent.click(report);
    expect(open).toHaveBeenLastCalledWith("report.pdf", { wide: false });
    fireEvent.click(screen.getByRole("button", { name: "the report" }));
    expect(open).toHaveBeenCalledTimes(2);
    expect(asked("/files/download")).toEqual([]);
  });

  it("WEB-U-762 shows four pictures, and the others on a press, each read once", async () => {
    const names = Array.from({ length: 32 }, (_, index) => `f${index + 1}.png`);
    for (const name of names) files[name] = {};
    const { container } = await show(
      names.map((name) => `![${name}](${name})`).join("\n"),
    );
    await drawn(container, 4);
    expect(paths("/files/content")).toEqual(names.slice(0, 4));
    fireEvent.click(screen.getByRole("button", { name: "Show 28 more" }));
    await drawn(container, 32);
    expect(
      screen.getByRole("button", { name: "Open f5.png: f5.png" }),
    ).toHaveFocus();
    expect(paths("/files/content")).toEqual(names);
    expect(screen.queryByRole("button", { name: /more$/ })).toBeNull();
  });

  it("WEB-U-763 asks for nothing from the internet, from outside the workspace or from our own address", async () => {
    const { container } = await show(
      [
        "![a](https://example.com/pixel.png)",
        "![b](data:image/gif;base64,R0lGODlhAQABAAAAACw=)",
        "![c](//host/x.png)",
        "![d](/api/v1/auth/me)",
        "![e](../../etc/passwd)",
      ].join("\n\n"),
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container).toHaveTextContent("a (https://example.com/pixel.png)");
    expect(fetch).not.toHaveBeenCalled();
  });

  it("WEB-U-764 says that a file changed since the answer, and opens it as it is now", async () => {
    files["chart.png"] = { at: AFTER };
    const { container } = await show("![Sales](chart.png)");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open chart.png. Changed since this answer",
      }),
    );
    expect(open).toHaveBeenCalledExactlyOnceWith("chart.png", { wide: true });
    expect(container.querySelector("img")).toBeNull();
    expect(asked("/files/download")).toEqual([]);
  });

  it("WEB-U-764 the first of two answers has the card as soon as the second is read", async () => {
    files["chart.png"] = {};
    const first = await show("![Sales](chart.png)");
    await drawn(first.container, 1);
    files["chart.png"] = { at: AFTER };
    const second = render(view("![Sales](chart.png)", "2026-12-24T11:00:09Z"));
    await drawn(second.container, 1);
    expect(
      await within(first.container).findByText("Changed since this answer"),
    ).toBeVisible();
  });

  it("WEB-U-764 shows a file changed again before its turn ended (the end counts, not the words)", async () => {
    files["chart.png"] = { at: "2026-12-24T10:00:05Z" };
    const { container } = await show("![Sales](chart.png)");
    await drawn(container, 1);
  });

  it("WEB-U-764 a file that isn't there has nothing to press", async () => {
    await show("![Sales](draft.png)");
    expect(await screen.findByText("Not in the workspace now")).toBeVisible();
    expect(screen.getByText("draft.png")).toBeVisible();
    expect(screen.queryByRole("button")).toBeNull();
  });

  // A model writes a site's name as a link without its scheme: that reads as a file's name, and no such file is there.
  it("WEB-U-804 a link to nothing stays words, unless its ending is a file's", async () => {
    await show(
      "- [example.com](example.com)\n- [The report](report.pdf)\n- [Letter](out/Letter.DOCX)",
    );
    await waitFor(() =>
      expect(screen.getAllByText("Not in the workspace now")).toHaveLength(2),
    );
    expect(screen.getByText("report.pdf")).toBeVisible();
    expect(screen.getByText("Letter.DOCX")).toBeVisible();
    const words = screen.getByText("example.com");
    expect(words.closest(".shown-card")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("WEB-U-804 a missing picture keeps its card, whatever its ending", async () => {
    await show("![The plan](plan)");
    expect(await screen.findByText("Not in the workspace now")).toBeVisible();
  });

  it("WEB-U-804 a link to a file that is there is a card, whatever its ending", async () => {
    files["Makefile"] = { size: 900 };
    await show("[Makefile](Makefile)");
    expect(
      await screen.findByRole("button", { name: /^Open Makefile\. File · / }),
    ).toBeVisible();
  });

  it("WEB-U-837 draws a chart with a gateway from before 18.7.0, which refuses the word", async () => {
    files["chart.png"] = {};
    const answers = fetch.getMockImplementation();
    fetch.mockImplementation((input: unknown) =>
      new URL(String(input), "http://localhost").searchParams.has("if_awake")
        ? Promise.resolve(new Response("unknown field", { status: 400 }))
        : (answers?.(input) as Promise<Response>),
    );
    const { container } = await show("![Sales by month](chart.png)");
    await drawn(container, 1);
  });

  it("WEB-U-837 asks once for a path the gateway refuses", async () => {
    files["chart.png"] = { status: 400, code: "path_invalid" };
    await show("![Sales by month](chart.png)");
    await waitFor(() => expect(asked("/files/content")).toHaveLength(1));
    await settleLazy();
    expect(asked("/files/content")).toHaveLength(1);
  });

  it("WEB-U-765 asleep: the card says so, and shows the picture once a press has opened the file", async () => {
    files["chart.png"] = { status: 409, code: "sandbox_not_ready" };
    const { container } = await show("![Sales](chart.png)");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open chart.png. Press to open",
      }),
    );
    expect(open).toHaveBeenCalledOnce();
    expect(paths("/files/content")).toEqual(["chart.png"]);
    // The panel's own read, which may wake the sandbox, finds the file.
    files["chart.png"] = {};
    act(() => {
      client.setQueryData(["file", conversationId, "chart.png"], {
        path: "chart.png",
        size: 4,
        modified_at: BEFORE,
        etag: '"1"',
        binary: true,
        truncated: false,
        text: null,
      });
    });
    await drawn(container, 1);
  });

  it("WEB-U-765 fallen asleep before its bytes were read, the card says so too", async () => {
    files["chart.png"] = {};
    const answers = fetch.getMockImplementation();
    fetch.mockImplementation((input: unknown) =>
      String(input).includes("/files/download")
        ? Promise.resolve(
            Response.json(
              {
                error: {
                  code: "sandbox_not_ready",
                  message: "No",
                  retryable: false,
                },
              },
              { status: 409 },
            ),
          )
        : (answers?.(input) as Promise<Response>),
    );
    await show("![Sales](chart.png)");
    expect(
      await screen.findByRole("button", {
        name: "Open chart.png. Press to open",
      }),
    ).toBeVisible();
  });

  it("WEB-U-765 a picture over 10 MB is a card with its size, its bytes never asked for", async () => {
    files["photo.jpg"] = { size: 40_000_000 };
    await show("![The harbour](photo.jpg)");
    expect(
      await screen.findByRole("button", {
        name: /^Open photo\.jpg\. Image · /,
      }),
    ).toBeVisible();
    expect(asked("/files/download")).toEqual([]);
  });

  it("WEB-U-765 a picture that can't be drawn becomes a card", async () => {
    files["chart.png"] = {};
    const { container } = await show("![Sales](chart.png)");
    await drawn(container, 1);
    fireEvent.error(container.querySelector("img") as HTMLImageElement);
    expect(
      await screen.findByRole("button", {
        name: /^Open chart\.png\. Image · /,
      }),
    ).toBeVisible();
  });

  it("WEB-U-765 an empty picture, and a folder with a picture's name, are cards", async () => {
    files["empty.png"] = { size: 0 };
    // The gateway's word for a path that is no file.
    files["charts.png"] = { status: 400, code: "path_invalid" };
    const { container } = await show(
      "![Empty](empty.png)\n\nand\n\n![Charts](charts.png)\n\nand\n\n[All of them](charts/)",
    );
    await drawn(container, 1);
    fireEvent.error(container.querySelector("img") as HTMLImageElement);
    expect(
      await screen.findByRole("button", {
        name: /^Open empty\.png\. Image · 0/,
      }),
    ).toBeVisible();
    expect(screen.getByText("charts.png")).toBeVisible();
    expect(screen.getByText("Not in the workspace now")).toBeVisible();
    expect(screen.queryByRole("button", { name: /charts/ })).toBeNull();
    expect(container).toHaveTextContent("All of them");
  });

  it("WEB-U-764 an answer from long before the upgrade shows its file, and says when it has changed since", async () => {
    // Written by a release that showed no files: the words are all there is, and nothing of them is converted.
    files["chart.png"] = { at: "2026-03-02T09:00:00Z" };
    files["plan.png"] = { at: "2026-08-01T09:00:00Z" };
    const { container } = await show(
      "![Sales](chart.png)\n\nand\n\n![The plan](/workspace/plan.png)",
      "2026-03-02T09:00:30Z",
    );
    await drawn(container, 1);
    expect(
      screen.getByRole("button", { name: "Open chart.png: Sales" }),
    ).toBeVisible();
    expect(
      screen.getByRole("button", {
        name: "Open plan.png. Changed since this answer",
      }),
    ).toBeVisible();
  });

  it.each([
    ["<my chart.png>", "my chart.png"],
    ["my%20chart.png", "my chart.png"],
    ["<sales #3.png>", "sales #3.png"],
    ["<图 表.PNG>", "图 表.PNG"],
  ])("WEB-U-761 a name as it is written, %s", async (written, path) => {
    files[path] = {};
    const { container } = await show(`![Sales](${written})`);
    await drawn(container, 1);
    expect(paths("/files/content")).toEqual([path]);
    expect(
      screen.getByRole("button", { name: `Open ${path}: Sales` }),
    ).toBeVisible();
  });

  it("WEB-U-765 an SVG is drawn from a data: address, never from one of the page's own", async () => {
    files["plan.svg"] = {};
    const { container } = await show("![The plan](plan.svg)");
    await drawn(container, 1);
    expect(container.querySelector("img")?.getAttribute("src")).toMatch(
      /^data:image\/svg\+xml;base64,/,
    );
  });

  /** Says whether an answer's file, by its words, is near the screen. */
  function screenOf() {
    const sight = new Map<string, (near: boolean) => void>();
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        readonly #told: (entries: { isIntersecting: boolean }[]) => void;
        constructor(told: (entries: { isIntersecting: boolean }[]) => void) {
          this.#told = told;
        }
        observe = (element: Element) =>
          sight.set(element.textContent, (near) =>
            this.#told([{ isIntersecting: near }]),
          );
        disconnect = vi.fn();
      },
    );
    return (words: string, near: boolean) =>
      act(async () => {
        const told = sight.get(words);
        if (!told) throw new Error(`Nobody watches ${words}`);
        told(near);
        await Promise.resolve();
      });
  }
  /** As the open Files panel does at each start and end of a run. */
  const runEnds = () =>
    act(() => client.invalidateQueries({ queryKey: ["file", conversationId] }));

  it("WEB-U-918 a file out of sight is read again once it comes back, and only when a run began or ended", async () => {
    const move = screenOf();
    files["above.png"] = {};
    files["here.png"] = {};
    const { container } = await show(
      "![Above](above.png)\n\n![Here](here.png)\n\n[Gone](gone.png)",
    );
    expect(asked("/files/content")).toHaveLength(0);
    for (const words of ["Above", "Here", "Gone"]) await move(words, true);
    await drawn(container, 2);
    await screen.findByText("Not in the workspace now");
    expect(asked("/files/content")).toHaveLength(3);
    // Scrolling alone asks nothing again, for a file that isn't there no more than for one that is.
    for (const words of ["Above", "Gone"])
      for (const near of [false, true, false]) await move(words, near);
    expect(asked("/files/content")).toHaveLength(3);

    fetch.mockClear();
    await runEnds();
    await runEnds();
    expect(paths("/files/content")).toEqual(["here.png", "here.png"]);
    await drawn(container, 2);
    fetch.mockClear();
    for (const near of [true, false, true]) await move("Above", near);
    await waitFor(() => expect(paths("/files/content")).toEqual(["above.png"]));
    // So does a file that wasn't there: the run may have made it.
    files["gone.png"] = {};
    for (const near of [true, false, true]) await move("Gone", near);
    await drawn(container, 3);
    expect(paths("/files/content")).toEqual(["above.png", "gone.png"]);
  });

  it("WEB-U-918 a file that changed while out of sight is shown as it is now", async () => {
    const move = screenOf();
    files["kept.png"] = {};
    files["live.png"] = {};
    const { container } = render(
      <>
        {view("![Kept](kept.png)", ENDED)}
        {view("![Live](live.png)", null)}
      </>,
    );
    await settleLazy();
    for (const words of ["Kept", "Live"]) await move(words, true);
    await drawn(container, 2);
    for (const words of ["Kept", "Live"]) await move(words, false);
    files["kept.png"] = { at: AFTER };
    files["live.png"] = { at: AFTER };
    await runEnds();
    fetch.mockClear();
    for (const words of ["Kept", "Live"]) await move(words, true);
    // Not the file that the finished answer means any more; the unfinished one's picture is drawn anew.
    await screen.findByText("Changed since this answer");
    await waitFor(() => expect(paths("/files/download")).toEqual(["live.png"]));
    await drawn(container, 1);
  });

  it("WEB-U-918 a run's end in a long talk reads as many files as are in sight", async () => {
    const move = screenOf();
    const names = Array.from({ length: 40 }, (_, at) => `Chart ${at}`);
    for (const at of names.keys()) files[`${at}.png`] = {};
    const { container } = render(
      <>
        {names.map((name, at) => (
          <div key={name}>{view(`![${name}](${at}.png)`, ENDED)}</div>
        ))}
      </>,
    );
    await settleLazy();
    // Read down to the end, as a person does: the last three stay in sight.
    for (const name of names) await move(name, true);
    await drawn(container, 40);
    for (const name of names.slice(0, -3)) await move(name, false);
    fetch.mockClear();
    await runEnds();
    expect(paths("/files/content").sort()).toEqual([
      "37.png",
      "38.png",
      "39.png",
    ]);
    await drawn(container, 40);
  });

  it.each(["scrolled back to", "looked at again"])(
    "WEB-U-922 a file whose read at a run's end was lost with the line is read again once it is %s",
    async (how) => {
      const move = screenOf();
      files["chart.png"] = {};
      const { container } = await show("![Sales](chart.png)");
      await move("Sales", true);
      await drawn(container, 1);

      files["chart.png"] = { lost: true };
      fetch.mockClear();
      await runEnds();
      await waitFor(() => expect(asked("/files/content")).not.toHaveLength(0));
      await waitFor(() => expect(client.isFetching()).toBe(0));
      // What it had stays meanwhile; the line is back, and the run had changed the file.
      await drawn(container, 1);
      files["chart.png"] = { at: AFTER };
      fetch.mockClear();
      if (how === "scrolled back to")
        for (const near of [false, true]) await move("Sales", near);
      else act(() => void window.dispatchEvent(new Event("visibilitychange")));
      await screen.findByText("Changed since this answer");
      expect(paths("/files/content")).toEqual(["chart.png"]);

      // That was an answer: from now on scrolling asks nothing again.
      for (const near of [false, true, false, true]) await move("Sales", near);
      expect(paths("/files/content")).toEqual(["chart.png"]);
    },
  );

  it("WEB-U-922 an environment at rest is an answer: scrolling doesn't ask again", async () => {
    const move = screenOf();
    files["chart.png"] = {};
    const { container } = await show("![Sales](chart.png)");
    await move("Sales", true);
    await drawn(container, 1);
    files["chart.png"] = { status: 409, code: "sandbox_not_ready" };
    fetch.mockClear();
    await runEnds();
    await waitFor(() => expect(paths("/files/content")).toEqual(["chart.png"]));
    await waitFor(() => expect(client.isFetching()).toBe(0));
    for (const near of [false, true, false, true]) await move("Sales", near);
    expect(paths("/files/content")).toEqual(["chart.png"]);
    await drawn(container, 1);
  });

  it("WEB-U-766 while the answer is written, asks for nothing until the line is finished, then once", async () => {
    files["chart.png"] = {};
    const whole = "Here:\n\n![Sales](chart.png)\n\nThe end.";
    const finished = whole.indexOf("The end.");
    const { container, rerender } = render(view("", null, true));
    await settleLazy();
    for (let cut = 1; cut <= finished; cut += 1)
      rerender(view(whole.slice(0, cut), null, true));
    await settleLazy();
    expect(fetch).not.toHaveBeenCalled();
    for (let cut = finished + 1; cut <= whole.length; cut += 1)
      rerender(view(whole.slice(0, cut), null, true));
    await drawn(container, 1);
    expect(paths("/files/content")).toEqual(["chart.png"]);
    expect(paths("/files/download")).toEqual(["chart.png"]);
  });

  it("WEB-U-763 draws nothing where a page has no files to open: a channel, a document in the panel", async () => {
    const { container } = render(
      <AssistantMarkdown text="![Sales](chart.png)" />,
    );
    await settleLazy();
    expect(container).toHaveTextContent("Sales (chart.png)");
    expect(fetch).not.toHaveBeenCalled();
  });
});
