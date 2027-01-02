import {
  focusManager,
  QueryClient,
  QueryClientProvider,
} from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import type { FileContent, SitePass } from "../protocol/generated/api";
import { conversationId, ready } from "../test/frames";
import { LIMITS } from "../test/user";
import { apply, emptyTranscript } from "../transcript/reducer";

import { FilePreview } from "./FilePreview";
import { FilesPanel } from "./FilesPanel";
import { heldPages } from "./freeze-watch";
import { readFor } from "./page-asks";
import { PagePreview } from "./PagePreview";

const page = (path: string, text: string) =>
  ({
    path,
    size: text.length,
    modified_at: "2026-01-01T00:00:00Z",
    etag: "e1",
    binary: false,
    truncated: false,
    text,
  }) satisfies FileContent;

const base = `/api/v1/conversations/${conversationId}/site/p4ss/`;
let pass: { status: number; body: unknown };
let files: Record<string, FileContent>;
const fetch = vi.fn();
const mints = () =>
  fetch.mock.calls.filter(([input]) =>
    new URL(input as string, "http://localhost").pathname.endsWith("/site"),
  );

beforeEach(() => {
  files = {};
  pass = {
    status: 201,
    body: {
      pass: "p4ss",
      folder: "sg-weather-map",
      url: `${base}sg-weather-map/`,
      expires_in_seconds: 900,
      network: { any: false, hosts: ["unpkg.com"] },
    } satisfies SitePass,
  };
  fetch.mockReset().mockImplementation((input, init?: RequestInit) => {
    const url = new URL(input as string, "http://localhost");
    if (url.pathname.endsWith("/site") && init?.method === "POST")
      return Promise.resolve(Response.json(pass.body, { status: pass.status }));
    return Promise.resolve(
      Response.json(files[url.searchParams.get("path") ?? ""], { status: 200 }),
    );
  });
  vi.stubGlobal("fetch", fetch);
});
afterEach(() => vi.unstubAllGlobals());

/** What the page's reporter says once the browser has refused loads on `hosts` (GW-U-310). */
async function refused(hosts: string[]) {
  const frame = await screen.findByTitle<HTMLIFrameElement>(/^Preview of /);
  await waitFor(() => expect(frame.getAttribute("src")).toContain("/site/"));
  act(() => {
    window.dispatchEvent(
      new MessageEvent("message", {
        data: {
          type: "tqa-site-report",
          kind: "blocked",
          paths: hosts,
          more: 0,
        },
        origin: "null",
        source: frame.contentWindow,
      }),
    );
  });
}

/** Everything a panel needs around it, for a signed-in person. */
function around() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  client.setQueryData(["session"], {
    id: "user-1",
    email: "person@example.com",
    role: "member",
    internet: "none",
    limits: LIMITS,
  });
  return function Around({ children }: { children: ReactNode }) {
    return (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
  };
}

function show(path: string) {
  return render(
    <FilePreview
      conversationId={conversationId}
      path={path}
      onBack={vi.fn()}
    />,
    { wrapper: around() },
  );
}

const weather =
  '<link rel="stylesheet" href="style.css"><script src="https://unpkg.com/three@0.170.0/build/three.module.js"></script>' +
  "<script>fetch('https://api.data.gov.sg/v1/environment/air-temperature')</script>";

// The owner (12 Nov 2026): "most of sites has many files, not single page". A page is framed from its folder served
// as a site, so its own CSS, scripts, pictures and links load; outside hosts follow the install's network setting.
describe("WEB-U-470 a web page is previewed with its folder's files", () => {
  it("frames the page from its folder's site address, with scripts on and only allow-scripts", async () => {
    files["sg-weather-map/index.html"] = page(
      "sg-weather-map/index.html",
      weather,
    );
    show("sg-weather-map/index.html");
    const frame = await screen.findByTitle("Preview of index.html");
    await waitFor(() =>
      expect(frame.getAttribute("src")).toBe(
        `${base}sg-weather-map/index.html`,
      ),
    );
    expect(frame.getAttribute("sandbox")).toBe("allow-scripts");
    expect(frame.getAttribute("referrerpolicy")).toBe("no-referrer");
    const [[, init]] = mints() as [[string, RequestInit]];
    expect(JSON.parse(init.body as string)).toEqual({
      folder: "sg-weather-map",
    });
  });

  it("opens a page that isn't the folder's index by its own name, and a page at the top by the root", async () => {
    pass.body = { ...(pass.body as SitePass), folder: "", url: base };
    files["My report.html"] = page("My report.html", "<p>hi</p>");
    show("My report.html");
    const frame = await screen.findByTitle("Preview of My report.html");
    await waitFor(() =>
      expect(frame.getAttribute("src")).toBe(`${base}My%20report.html`),
    );
    const [[, init]] = mints() as [[string, RequestInit]];
    expect(JSON.parse(init.body as string)).toEqual({ folder: "" });
  });

  it("Stop scripts reloads the page without them, and Run scripts brings them back", async () => {
    files["site/index.html"] = page(
      "site/index.html",
      "<p>hi</p><script>document.title = 'hi'</script>",
    );
    show("site/index.html");
    await screen.findByTitle("Preview of index.html");
    fireEvent.click(screen.getByRole("button", { name: "Stop scripts" }));
    const stopped = screen.getByTitle("Preview of index.html");
    expect(stopped.getAttribute("sandbox")).toBe("");
    expect(screen.getByText("Scripts are stopped")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Run scripts" }));
    expect(
      screen.getByTitle("Preview of index.html").getAttribute("sandbox"),
    ).toBe("allow-scripts");
  });

  it("names the hosts the network setting blocks, and none that it allows", async () => {
    files["sg-weather-map/index.html"] = page(
      "sg-weather-map/index.html",
      weather,
    );
    show("sg-weather-map/index.html");
    await refused(["api.data.gov.sg", "unpkg.com"]);
    const line = await screen.findByText(/^Blocked by the network setting:/);
    expect(line.textContent).toBe(
      "Blocked by the network setting: api.data.gov.sg",
    );
    expect(line.textContent).not.toContain("unpkg.com");
    expect(line.querySelector("a")).toBeNull();
  });

  // WEB-U-748 (18.6.1; a real case of 22 Dec 2026): the line named every address a script held, React's error texts and
  // licences among them, for an app that loads nothing. It names what the browser refused, as the page's reporter says.
  it("WEB-U-748 names no site that a script only holds, and each one that was refused, a later one too", async () => {
    files["app/index.html"] = page(
      "app/index.html",
      '<div id="root"></div><script>const docs = "https://react.dev/errors/"; // "https://github.com/x"</script>',
    );
    show("app/index.html");
    await refused([]);
    expect(screen.queryByText(/Blocked by the network setting/)).toBeNull();
    await refused(["fonts.example.org"]);
    const line = await screen.findByText(/^Blocked by the network setting:/);
    expect(line.textContent).toBe(
      "Blocked by the network setting: fonts.example.org",
    );
    await refused(["fonts.example.org", "api.example.org"]);
    expect(line.textContent).toBe(
      "Blocked by the network setting: fonts.example.org and api.example.org",
    );
    await refused(["<b>x</b>", "a site of theirs"]);
    expect(screen.queryByText(/Blocked by the network setting/)).toBeNull();
  });

  it("WEB-U-748 stands under the page, so its coming moves nothing of it", async () => {
    files["app/index.html"] = page("app/index.html", "<p>x</p>");
    show("app/index.html");
    await refused(["fonts.example.org"]);
    const line = await screen.findByText(/^Blocked by the network setting:/);
    expect(
      screen.getByTitle(/^Preview of /).compareDocumentPosition(line) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("WEB-U-748 stays while scripts are stopped, and a new run starts with nothing said", async () => {
    files["app/index.html"] = page(
      "app/index.html",
      "<script>fetch('https://api.example.org')</script>",
    );
    show("app/index.html");
    await refused(["api.example.org"]);
    const said = () => screen.queryByText(/^Blocked by the network setting:/);
    expect(said()).not.toBeNull();
    // Its refused pictures and styles are still missing, and nothing can say so any more.
    fireEvent.click(screen.getByRole("button", { name: "Stop scripts" }));
    expect(said()?.textContent).toBe(
      "Blocked by the network setting: api.example.org",
    );
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    expect(said()).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Run scripts" }));
    expect(said()).toBeNull();
  });

  it("WEB-U-748 names a host once and whole: without its last dot, and never one cut short", async () => {
    files["app/index.html"] = page("app/index.html", "<p>x</p>");
    show("app/index.html");
    // Cut at 120 characters it would read as another host, a well-formed one.
    const long = `${"a".repeat(60)}.${"b".repeat(62)}.example.org`;
    await refused(["example.org.", long, "b.example.org", "b.example.org."]);
    expect(
      (await screen.findByText(/^Blocked by the network setting:/)).textContent,
    ).toBe("Blocked by the network setting: example.org and b.example.org");
  });

  it("says nothing of hosts when the network setting reaches any host", async () => {
    pass.body = {
      ...(pass.body as SitePass),
      network: { any: true, hosts: [] },
    };
    files["sg-weather-map/index.html"] = page(
      "sg-weather-map/index.html",
      weather,
    );
    show("sg-weather-map/index.html");
    const frame = await screen.findByTitle("Preview of index.html");
    await waitFor(() => expect(frame.getAttribute("src")).toContain("/site/"));
    expect(screen.queryByText(/Blocked by the network setting/)).toBeNull();
    expect(screen.queryByText(/Previews run offline/)).toBeNull();
  });

  it("falls back to the single-page view when the site can't be opened", async () => {
    pass = {
      status: 409,
      body: {
        error: {
          code: "site_passes_limit",
          message: "limit",
          retryable: false,
        },
      },
    };
    files["out/report.html"] = page("out/report.html", "<p>hi</p>");
    show("out/report.html");
    const frame = await screen.findByTitle("Preview of report.html");
    await waitFor(() =>
      expect(
        new URL(frame.getAttribute("src") ?? "", "http://localhost").pathname,
      ).toBe(`/api/v1/conversations/${conversationId}/files/view`),
    );
  });
});

// TEST: WEB-U-860
// WEB-U-860 (found on the real stack on 28 Dec 2026, WEB-E2E-326): the server forgets a preview's address at a restart
// and after 15 unused minutes. A link pressed in the preview then showed the server's error as text, and Reload opened
// the same address again.
describe("WEB-U-860 a preview whose address the server has forgotten takes a new one", () => {
  const at = (name: string) =>
    `/api/v1/conversations/${conversationId}/site/${name}/shop/index.html`;
  const frame = () =>
    screen.getByTitle<HTMLIFrameElement>("Preview of index.html");
  let live: string[];
  let minted: number;
  beforeEach(() => {
    live = [];
    minted = 0;
    files["shop/index.html"] = page("shop/index.html", "<h1>Our shop</h1>");
    const others = fetch.getMockImplementation();
    fetch.mockImplementation((input, init?: RequestInit) => {
      const { pathname } = new URL(input as string, "http://localhost");
      if (pathname.endsWith("/site")) {
        const name = `pass-${String(++minted)}`;
        live.push(name);
        const url = at(name).replace("index.html", "");
        return Promise.resolve(
          Response.json(
            { ...(pass.body as SitePass), pass: name, folder: "shop", url },
            { status: 201 },
          ),
        );
      }
      if (init?.method === "HEAD")
        return Promise.resolve(
          new Response(null, {
            status: live.some((name) => pathname === at(name)) ? 200 : 404,
          }),
        );
      return others?.(input, init) as Promise<Response>;
    });
  });
  async function opened() {
    show("shop/index.html");
    await waitFor(() => expect(frame().getAttribute("src")).toBe(at("pass-1")));
    fireEvent.load(frame());
    await settled();
  }
  /** Lets what a load or a press asked for be answered. */
  const settled = () =>
    act(() => new Promise<void>((resolve) => setTimeout(resolve, 20)));

  it("after a link in it, and shows the chosen page again", async () => {
    await opened();
    live = [];
    fireEvent.load(frame());
    await waitFor(() => expect(frame().getAttribute("src")).toBe(at("pass-2")));
    // The new one answers: nothing more is asked for.
    fireEvent.load(frame());
    await settled();
    expect(minted).toBe(2);
  });

  it("at Reload, and only then: a task has eight at most", async () => {
    await opened();
    for (let press = 0; press < 3; press++) {
      const before = frame();
      fireEvent.click(screen.getByRole("button", { name: "Reload" }));
      await waitFor(() => expect(frame()).not.toBe(before));
    }
    expect(minted).toBe(1);
    live = [];
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(frame().getAttribute("src")).toBe(at("pass-2")));
    expect(minted).toBe(2);
  });

  it("once, when the page itself is gone and no address answers", async () => {
    await opened();
    live = [];
    const others = fetch.getMockImplementation();
    fetch.mockImplementation((input, init?: RequestInit) =>
      init?.method === "HEAD"
        ? Promise.resolve(new Response(null, { status: 404 }))
        : (others?.(input, init) as Promise<Response>),
    );
    for (let load = 0; load < 4; load++) {
      fireEvent.load(frame());
      await settled();
    }
    expect(minted).toBe(2);
  });

  it("not when the server can't be reached or answers something else", async () => {
    await opened();
    const others = fetch.getMockImplementation();
    for (const answer of [
      () => Promise.reject(new TypeError("offline")),
      () => Promise.resolve(new Response(null, { status: 503 })),
    ]) {
      fetch.mockImplementation((input, init?: RequestInit) =>
        init?.method === "HEAD"
          ? answer()
          : (others?.(input, init) as Promise<Response>),
      );
      fireEvent.load(frame());
      await settled();
      const before = frame();
      fireEvent.click(screen.getByRole("button", { name: "Reload" }));
      await waitFor(() => expect(frame()).not.toBe(before));
    }
    expect(minted).toBe(1);
  });
});

// On a microVM the folder is read through the task's sandbox. The page's own question for a new pass finds it at rest
// (GW-I-660), and a pass ends 15 minutes after its last use: a frame made anew by a press then showed an error (found in
// reading on 27 Dec 2026). A frame's own files start no sandbox either (GW-I-675), so the press has to, however old its
// pass is.
describe("WEB-U-836 a press that frames a page anew takes a new pass as a person", () => {
  let resting = false;
  /** The passes asked for: "page" for the page's own question, "person" for a press. */
  let asked: string[] = [];
  let mintedAt = 0;
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    resting = false;
    asked = [];
    files["app/index.html"] = page(
      "app/index.html",
      "<p>hi</p><script>document.title = 'hi'</script>",
    );
    fetch.mockImplementation((input, init?: RequestInit) => {
      const url = new URL(input as string, "http://localhost");
      const minting = url.pathname.endsWith("/site") && init?.method === "POST";
      const body = minting
        ? (JSON.parse(init.body as string) as { if_awake?: boolean })
        : null;
      const quiet =
        body?.if_awake === true || url.searchParams.get("if_awake") === "true";
      if (minting) asked.push(quiet ? "page" : "person");
      // A framed file, as the page looks whether its address still answers: a pass ends 15 minutes after its use, and
      // no file of it starts the sandbox (GW-I-675).
      if (init?.method === "HEAD") {
        const lapsed = Date.now() - mintedAt >= 15 * 60_000;
        return Promise.resolve(
          new Response(null, { status: lapsed ? 404 : resting ? 409 : 200 }),
        );
      }
      if (quiet && resting)
        return Promise.resolve(
          Response.json(
            {
              error: {
                code: "sandbox_not_ready",
                message: "At rest.",
                retryable: false,
              },
            },
            { status: 409 },
          ),
        );
      resting = false;
      const minted = `p${asked.length}`;
      if (minting) mintedAt = Date.now();
      return Promise.resolve(
        minting
          ? Response.json(
              {
                ...(pass.body as SitePass),
                pass: minted,
                folder: "app",
                url: `/api/v1/conversations/${conversationId}/site/${minted}/`,
              },
              { status: 201 },
            )
          : Response.json(files[url.searchParams.get("path") ?? ""]),
      );
    });
  });
  afterEach(() => {
    focusManager.setFocused(undefined);
    vi.useRealTimers();
  });

  const src = () =>
    screen.getByTitle("Preview of index.html").getAttribute("src");
  /** The person comes back to the tab `minutes` later. The freeze watch is told, or it takes the gap for a held page. */
  const back = async (minutes: number) => {
    await act(async () => {
      vi.setSystemTime(Date.now() + minutes * 60_000);
      document.dispatchEvent(new Event("visibilitychange"));
      focusManager.setFocused(false);
      focusManager.setFocused(true);
      await vi.advanceTimersByTimeAsync(20);
    });
  };

  it.each([
    ["Reload", 16],
    ["Stop scripts", 16],
    ["Reload", 1],
  ])("%s, %i minutes after the task went to rest", async (name, minutes) => {
    show("app/index.html");
    await screen.findByTitle("Preview of index.html");
    await waitFor(() => expect(src()).toContain("/site/p1/"));
    expect(asked).toEqual(["person"]);

    // Coming back starts nothing, and the page stays framed.
    resting = true;
    await back(minutes);
    expect(asked.filter((who) => who === "person")).toHaveLength(1);
    expect(resting).toBe(true);
    expect(src()).toContain("/site/p1/");

    fireEvent.click(screen.getByRole("button", { name }));
    await waitFor(() =>
      expect(asked.filter((who) => who === "person")).toHaveLength(2),
    );
    await waitFor(() => expect(src()).toContain(`/site/p${asked.length}/`));
    expect(resting).toBe(false);

    // One press, one start: the next question is the page's again.
    resting = true;
    await back(16);
    expect(asked.filter((who) => who === "person")).toHaveLength(2);
    expect(resting).toBe(true);
  });

  it("says so when no new address comes, frames nothing, and the next press tries again", async () => {
    show("app/index.html");
    await screen.findByTitle("Preview of index.html");
    resting = true;
    await back(1);
    const answers = fetch.getMockImplementation();
    let refusing = true;
    fetch.mockImplementation((input: unknown, init?: RequestInit) =>
      refusing && String(input).endsWith("/site") && init?.method === "POST"
        ? Promise.resolve(
            Response.json(
              { error: { code: "internal", message: "No.", retryable: false } },
              { status: 500 },
            ),
          )
        : (answers?.(input, init) as Promise<Response>),
    );
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    expect(
      await screen.findByText("The files could not be loaded."),
    ).toBeVisible();
    expect(screen.queryByTitle("Preview of index.html")).toBeNull();
    refusing = false;
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(src()).toContain(`/site/p${asked.length}/`));
    expect(screen.queryByText("The files could not be loaded.")).toBeNull();
  });

  // With every pass taken the page is framed by itself; a version it found changed since is asked for quietly, but only
  // where the gateway knows that word: a frame has no second try (WEB-U-837).
  it.each([
    ["of this release", false],
    ["from before 18.7.0", true],
  ])("frames a changed page from a gateway %s", async (_, older) => {
    const answers = fetch.getMockImplementation();
    fetch.mockImplementation((input: unknown, init?: RequestInit) =>
      String(input).endsWith("/site") && init?.method === "POST"
        ? Promise.resolve(
            Response.json(
              {
                error: {
                  code: "site_passes_limit",
                  message: "No.",
                  retryable: false,
                },
              },
              { status: 409 },
            ),
          )
        : (answers?.(input, init) as Promise<Response>),
    );
    const framed = (etag: string) => (
      <PagePreview
        conversationId={conversationId}
        path="app/index.html"
        name="index.html"
        size={10}
        etag={etag}
        limit={1000}
        text="<p>hi</p>"
      />
    );
    // The page's own look at the file, which found it changed, was the gateway's word on that.
    const looked = readFor(["file"], new AbortController().signal, (quiet) =>
      older && quiet
        ? Promise.reject(new ApiError(400, "unknown", ""))
        : Promise.resolve("e2"),
    );
    expect(await looked).toBe("e2");
    const { rerender } = render(framed("e1"), { wrapper: around() });
    await waitFor(() => expect(src()).toContain("/files/view?"));
    expect(src()).not.toContain("if_awake");
    rerender(framed("e2"));
    await waitFor(() => expect(src()?.includes("if_awake")).toBe(!older));
  });

  it("Run scripts, after they were stopped", async () => {
    show("app/index.html");
    await screen.findByTitle("Preview of index.html");
    fireEvent.click(screen.getByRole("button", { name: "Stop scripts" }));
    await screen.findByRole("button", { name: "Run scripts" });
    await back(0);
    const before = asked.filter((who) => who === "person").length;
    resting = true;
    await back(16);
    fireEvent.click(screen.getByRole("button", { name: "Run scripts" }));
    await waitFor(() =>
      expect(asked.filter((who) => who === "person")).toHaveLength(before + 1),
    );
    await waitFor(() => expect(src()).toContain(`/site/p${asked.length}/`));
  });

  // An open page's script asks for its files without end, and that keeps no sandbox awake (GW-I-675): once the task's
  // environment rests, the page would stop without a word. The task's stream says so, and the panel then does.
  describe("WEB-U-889 a page whose environment went to rest says that it stopped", () => {
    const STOPPED =
      "This page has stopped updating: its environment is asleep.";
    type State = (typeof ready)["sandbox"]["state"];
    /** The panel on the page, and the task's stream telling it the environment's state. */
    const opened = async (backend: "firecracker" | "docker") => {
      const panel = (state: State) => (
        <FilesPanel
          conversationId={conversationId}
          running={false}
          version="1"
          target={{ path: "app/index.html", request: 1 }}
          transcript={apply(emptyTranscript(), {
            ...ready,
            sandbox: { ...ready.sandbox, backend, state },
          })}
          onClose={vi.fn()}
        />
      );
      const view = render(panel("idle"), { wrapper: around() });
      await waitFor(() => expect(src()).toContain("/site/p"));
      return async (state: State) => {
        await act(async () => {
          view.rerender(panel(state));
          await vi.advanceTimersByTimeAsync(20);
        });
      };
    };
    const persons = () => asked.filter((who) => who === "person").length;

    it("says it over the page, which stays, and Reload in the line wakes it", async () => {
      const tell = await opened("firecracker");
      expect(screen.queryByText(STOPPED)).toBeNull();
      const [was, before] = [src(), persons()];
      resting = true;
      await tell("destroyed");
      const line = (await screen.findByText(STOPPED)).parentElement;
      expect(line).toHaveAttribute("role", "status");
      expect(src()).toBe(was);
      expect(persons()).toBe(before);
      expect(resting).toBe(true);

      fireEvent.click(within(line!).getByRole("button", { name: "Reload" }));
      await waitFor(() => expect(persons()).toBe(before + 1));
      await waitFor(() => expect(src()).toContain(`/site/p${asked.length}/`));
      expect(resting).toBe(false);
      expect(screen.queryByText(STOPPED)).toBeNull();
    });

    it("takes it back once the environment works again by itself", async () => {
      const tell = await opened("firecracker");
      const before = persons();
      resting = true;
      await tell("destroyed");
      await screen.findByText(STOPPED);
      // On its way up it still answers nothing.
      await tell("creating");
      expect(screen.getByText(STOPPED)).toBeVisible();
      resting = false;
      await tell("ready");
      await waitFor(() => expect(screen.queryByText(STOPPED)).toBeNull());
      expect(persons()).toBe(before);
    });

    it("says nothing on Docker, nor while another task keeps the workspace awake", async () => {
      const docker = await opened("docker");
      const heads = () =>
        fetch.mock.calls.filter(
          ([, init]) => (init as RequestInit | undefined)?.method === "HEAD",
        ).length;
      const before = heads();
      await docker("destroyed");
      expect(screen.queryByText(STOPPED)).toBeNull();
      expect(heads()).toBe(before);
      cleanup();
      const shared = await opened("firecracker");
      await shared("destroyed");
      expect(screen.queryByText(STOPPED)).toBeNull();
    });

    it("says nothing of a page that runs no scripts: it had nothing to update", async () => {
      files["app/index.html"] = page("app/index.html", "<p>hi</p>");
      const tell = await opened("firecracker");
      resting = true;
      await tell("destroyed");
      expect(screen.queryByText(STOPPED)).toBeNull();
      expect(src()).toContain("/site/p");
    });

    it("shows the line, never the server's own answer, after a link in the page", async () => {
      await opened("firecracker");
      resting = true;
      // The frame loaded what the link led to: the refusal, in the server's own words.
      fireEvent.load(screen.getByTitle("Preview of index.html"));
      expect(await screen.findByText(STOPPED)).toBeVisible();
      expect(screen.queryByTitle("Preview of index.html")).toBeNull();
      fireEvent.click(
        within(screen.getByText(STOPPED).parentElement!).getByRole("button", {
          name: "Reload",
        }),
      );
      await waitFor(() => expect(src()).toContain(`/site/p${asked.length}/`));
    });

    it.each(["a link in the page", "the task's stream"])(
      "says it too when the page's address ran out meanwhile, told by %s",
      async (by) => {
        const tell = await opened("firecracker");
        const before = persons();
        resting = true;
        vi.setSystemTime(Date.now() + 16 * 60_000);
        document.dispatchEvent(new Event("visibilitychange"));
        if (by === "the task's stream") await tell("destroyed");
        else fireEvent.load(screen.getByTitle("Preview of index.html"));
        expect(await screen.findByText(STOPPED)).toBeVisible();
        if (by !== "the task's stream")
          expect(screen.queryByTitle("Preview of index.html")).toBeNull();
        expect(persons()).toBe(before);
        fireEvent.click(
          within(screen.getByText(STOPPED).parentElement!).getByRole("button", {
            name: "Reload",
          }),
        );
        await waitFor(() => expect(src()).toContain(`/site/p${asked.length}/`));
        expect(screen.queryByText(STOPPED)).toBeNull();
      },
    );

    it("Open in a new tab wakes it first, and the tab gets the new address", async () => {
      heldPages.set(conversationId, "app/index.html", "e1", 8);
      const tell = await opened("firecracker");
      const link = screen.getByRole("link", { name: /in a new tab/ });
      expect(link).toHaveAttribute("href", src());
      resting = true;
      await tell("destroyed");
      const tab = { opener: window, location: { href: "" }, close: vi.fn() };
      const open = vi
        .spyOn(window, "open")
        .mockReturnValue(tab as unknown as Window);
      const before = persons();
      // Opened with the middle button there is no press to hear: that address wakes the environment itself.
      expect(link.getAttribute("href")).toContain("/files/view?");
      expect(link.getAttribute("href")).not.toContain("if_awake");
      fireEvent.click(link);
      expect(open).toHaveBeenCalledTimes(1);
      expect(tab.opener).toBeNull();
      await waitFor(() => expect(persons()).toBe(before + 1));
      await waitFor(() =>
        expect(tab.location.href).toContain(`/site/p${asked.length}/`),
      );
      expect(tab.close).not.toHaveBeenCalled();
      heldPages.forget(conversationId, "app/index.html", "e1");
      open.mockRestore();
    });
  });
});
