import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { FileContent, SitePass } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { LIMITS } from "../test/user";

import { FilePreview } from "./FilePreview";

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

function show(path: string) {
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
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  return render(
    <FilePreview
      conversationId={conversationId}
      path={path}
      onBack={vi.fn()}
    />,
    { wrapper },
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
