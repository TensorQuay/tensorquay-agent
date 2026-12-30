import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { User } from "../protocol/generated/api";
import { LIMITS } from "../test/user";

import type { SandboxBackend, SandboxBackendApi } from "./admin/templates";
import type { OverviewApi } from "./overview";
import { OverviewSettings } from "./OverviewSettings";
import { readinessNow } from "./readiness";
import { StatusSettings } from "./StatusSettings";

vi.mock("next/navigation", () => ({ useRouter: () => ({ replace: vi.fn() }) }));

const WAITS =
  "New tasks wait while their environment is being prepared. They start by themselves as soon as it's ready.";
const admin: User = {
  id: "0195d8c0-0000-7000-8000-000000000001",
  email: "admin@example.invalid",
  role: "admin",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};
const passing: Record<string, boolean> = {
  backend_preflight: true,
  image_present: true,
  runtime_revision: true,
  database: true,
  secret_store: true,
};
// As the gateway answers while no file system of the image stands: its revision isn't asked for.
const missing: Record<string, boolean> = {
  ...passing,
  image_present: false,
  runtime_revision: false,
  runtime_revision_asked: false,
};
const detail = (checks: Record<string, boolean>, backend = "firecracker") => ({
  ready: checks === passing,
  checks,
  sandbox: { backend, network_mode: "bridge" },
  templates: {
    default: "workstation",
    default_offered: true,
    default_reason: null,
    checks_pending: 0,
  },
  git_credentials_kept: { not_web_address: 0, waiting: 0 },
  runs_active: 0,
  sandboxes: {
    running: 0,
    oldest_seconds: 0,
    unowned: { containers: 0, networks: 0 },
    left_behind: {
      containers: 0,
      networks: 0,
      oldest_seconds: null,
      reason: null,
    },
    swept_at: null,
  },
});
type Rootfs = SandboxBackend["environments"][number]["rootfs"];
const engines = (workstation: Rootfs, minimal: Rootfs = "ready") =>
  ({
    default: "firecracker",
    chosen: null,
    configured: "firecracker",
    version: 1,
    docker: { ready: false, reason: "not_configured" },
    firecracker: { ready: true, reason: null },
    environments: [
      { name: "workstation", display_name: "Workstation", rootfs: workstation },
      { name: "minimal", display_name: "Minimal", rootfs: minimal },
    ],
    workspaces: { docker: 0, firecracker: 1 },
  }) satisfies SandboxBackend;

const fetch = vi.fn<typeof globalThis.fetch>();
beforeEach(() => {
  fetch.mockReset();
  vi.stubGlobal("fetch", fetch);
  return () => {
    vi.unstubAllGlobals();
  };
});

function status(checks: Record<string, boolean>, workstation: Rootfs) {
  fetch.mockImplementation(() =>
    Promise.resolve(Response.json(detail(checks), { status: 503 })),
  );
  const backend = {
    sandboxBackend: () => Promise.resolve(engines(workstation)),
  } as unknown as SandboxBackendApi;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <StatusSettings me={admin} backend={backend} />
    </QueryClientProvider>,
  );
}

// WEB-U-915: after an upgrade on microVMs Status said in red that new tasks can't start and that the image had to be
// built by hand, while the gateway was building it and new tasks waited for it (GW-I-745).
describe("WEB-U-915 new tasks wait for a build", () => {
  it("says on Status that they wait, with nothing to mend", async () => {
    status(missing, "building");
    expect(await screen.findByText(WAITS)).toHaveAttribute("data-tone", "warn");
    expect(
      screen.queryByText(/can't start|Build or load|New tasks fail/),
    ).toBeNull();
    expect(screen.queryByRole("heading", { name: "Agent image" })).toBeNull();
  });

  it.each<[string, Record<string, boolean>, Rootfs, number]>([
    ["the build failed", missing, "failed", 1],
    ["no build runs", missing, "missing", 1],
    [
      "something else fails too",
      { ...missing, database: false },
      "building",
      2,
    ],
  ])(
    "still says that they can't start where %s",
    async (_, checks, rootfs, count) => {
      status(checks, rootfs);
      expect(
        await screen.findByText(
          `New tasks can't start: ${count} problem${count > 1 ? "s" : ""} below.`,
        ),
      ).toHaveAttribute("data-tone", "danger");
      expect(screen.queryByText(WAITS)).toBeNull();
      expect(
        screen.getByRole("heading", { name: "Agent image" }),
      ).toBeVisible();
    },
  );

  it("says it on Overview", async () => {
    const none = () => Promise.resolve([]);
    const api: OverviewApi = {
      readiness: () => Promise.resolve({ ...detail(missing), preparing: true }),
      routes: none,
      people: () => Promise.resolve({ active: 1, invited: 0 }),
      internetAccess: () => Promise.resolve({ disabled: false, rules: 1 }),
      rotationDue: () => Promise.resolve(0),
      desktop: () => Promise.resolve(false),
    };
    render(
      <QueryClientProvider client={new QueryClient()}>
        <OverviewSettings me={admin} api={api} />
      </QueryClientProvider>,
    );
    const line = await screen.findByText(WAITS);
    expect(line.closest(".overview-line")).toHaveAttribute(
      "data-state",
      "warn",
    );
    expect(screen.queryByText(/New tasks can't start/)).toBeNull();
  });

  it("reads the checks once more where the build ended in between", async () => {
    const readiness = vi
      .fn()
      .mockResolvedValueOnce(detail(missing))
      .mockResolvedValue(detail(passing));
    const read = await readinessNow(readiness, () =>
      Promise.resolve(engines("ready")),
    );
    expect(read).toMatchObject({ ready: true, preparing: false });
    expect(readiness).toHaveBeenCalledTimes(2);
  });

  it("waits for the configured image's build where the default is another one, built already", async () => {
    const read = await readinessNow(
      () => Promise.resolve(detail(missing)),
      () => Promise.resolve(engines("ready", "building")),
    );
    expect(read).toMatchObject({ ready: false, preparing: true });
  });

  it("promises nothing while the default has no build, whatever else is built", async () => {
    const read = await readinessNow(
      () => Promise.resolve(detail(missing)),
      () => Promise.resolve(engines("missing", "building")),
    );
    expect(read.preparing).toBe(false);
  });

  it("leaves the checks as they are where that can't be read, and never asks beside Docker", async () => {
    const away = vi.fn(() => Promise.reject(new Error("away")));
    const read = () => Promise.resolve(detail(missing));
    expect(await readinessNow(read, away)).toMatchObject({
      ready: false,
      preparing: false,
    });
    expect(away).toHaveBeenCalledTimes(1);
    await readinessNow(() => Promise.resolve(detail(missing, "docker")), away);
    expect(away).toHaveBeenCalledTimes(1);
  });
});
