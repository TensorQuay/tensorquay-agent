import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { SandboxBackend, SandboxBackendApi } from "./admin/templates";
import { BackendForNow } from "./BackendForNow";

const READY = { ready: true, reason: null } as const;
const office = (rootfs: "ready" | "building" | "missing" | "failed") => ({
  name: "office",
  display_name: "Office",
  rootfs,
});

async function shown(overrides: Partial<SandboxBackend>) {
  const answer: SandboxBackend = {
    default: "firecracker",
    chosen: "firecracker",
    configured: "docker",
    version: 1,
    docker: READY,
    firecracker: READY,
    environments: [office("ready")],
    workspaces: { docker: 1, firecracker: 1 },
    ...overrides,
  };
  const api = { sandboxBackend: vi.fn(() => Promise.resolve(answer)) };
  const { container } = render(
    <QueryClientProvider client={new QueryClient()}>
      <BackendForNow api={api as unknown as SandboxBackendApi} />
    </QueryClientProvider>,
  );
  await vi.waitFor(() => expect(api.sandboxBackend).toHaveBeenCalled());
  await Promise.resolve();
  return container;
}

// WEB-U-912: microVMs are wanted and new workspaces go to Docker all the same: an administrator reads it where tasks
// run is chosen and on Status, and only while it is so.
describe("WEB-U-912 new workspaces run in Docker for now", () => {
  it("says it while microVMs can't start here", async () => {
    await shown({ firecracker: { ready: false, reason: "kvm" } });
    expect(
      await screen.findByText(
        "New workspaces run in Docker for now: microVMs can't start here.",
      ),
    ).toBeVisible();
  });

  it("names the environments whose build failed, and leads to where they are built again", async () => {
    await shown({ environments: [office("failed")] });
    expect(
      await screen.findByRole("link", { name: "Open Environments" }),
    ).toHaveAttribute("href", "/settings/environments");
    expect(
      await screen.findByText(
        "New workspaces with these environments run in Docker for now, because their build failed: Office.",
      ),
    ).toBeVisible();
  });

  it.each<[string, Partial<SandboxBackend>]>([
    ["all is built", {}],
    ["a build runs: tasks wait for it", { environments: [office("building")] }],
    [
      "Docker is the choice",
      { default: "docker", firecracker: { ready: false, reason: "kvm" } },
    ],
    [
      "Docker doesn't run either",
      {
        docker: { ready: false, reason: "not_running" },
        firecracker: { ready: false, reason: "kvm" },
      },
    ],
  ])("says nothing where %s", async (_, overrides) => {
    expect(await shown(overrides)).toBeEmptyDOMElement();
  });
});
