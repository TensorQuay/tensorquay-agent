import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";

import type { SandboxBackend, SandboxBackendApi } from "./admin/templates";
import { WhereTasksRun } from "./WhereTasksRun";

const READY = { ready: true, reason: null } as const;

function backend(overrides: Partial<SandboxBackend> = {}): SandboxBackend {
  return {
    default: "docker",
    chosen: null,
    configured: "docker",
    version: 0,
    docker: READY,
    firecracker: { ready: false, reason: "not_configured" },
    environments: [],
    workspaces: { docker: 12, firecracker: 0 },
    ...overrides,
  };
}

function fake(
  current: SandboxBackend,
  put?: SandboxBackendApi["putSandboxBackend"],
) {
  // The gateway's view: a save is what the next read answers.
  let latest = current;
  const saved: SandboxBackendApi["putSandboxBackend"] = (write) => {
    latest = {
      ...latest,
      default: write.default ?? latest.configured,
      chosen: write.default,
      version: latest.version + 1,
    };
    return Promise.resolve(latest);
  };
  return {
    sandboxBackend: vi.fn(() => Promise.resolve(latest)),
    putSandboxBackend: vi.fn(put ?? saved),
    buildRootfs: vi.fn(() => {
      latest = {
        ...latest,
        environments: latest.environments.map((item) =>
          item.rootfs === "ready"
            ? item
            : { ...item, rootfs: "building" as const },
        ),
      };
      return Promise.resolve(latest);
    }),
  };
}

function show(api: SandboxBackendApi) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(
    <QueryClientProvider client={cache}>
      <WhereTasksRun api={api} />
    </QueryClientProvider>,
  );
}

const save = () => screen.getByRole("button", { name: "Save" });

// Settings › Environments, "Where tasks run" (ADR-0006's amendment of 29 Nov 2026; WEB-U-555).
describe("WEB-U-555 where tasks run", () => {
  it("says where new workspaces run, why microVMs can't, the workspaces on each and the Desktop rule", async () => {
    show(fake(backend()));
    const docker = await screen.findByRole("radio", {
      name: "Docker containers",
    });
    expect(docker).toBeChecked();
    expect(
      screen.getByRole("radio", { name: "microVMs (Firecracker)" }),
    ).not.toBeChecked();
    expect(
      screen.getByText(/MicroVMs aren't set up on this installation/),
    ).toBeVisible();
    expect(
      screen.getByText("Workspaces in Docker containers: 12 · in microVMs: 0"),
    ).toBeVisible();
    expect(
      screen.getByText(
        "Desktop runs only in Docker containers, so a Desktop task always gets a Docker workspace.",
      ),
    ).toBeVisible();
    // Nothing changed: nothing to save. MicroVMs that aren't ready can't be saved either.
    expect(save()).toBeDisabled();
    fireEvent.click(
      screen.getByRole("radio", { name: "microVMs (Firecracker)" }),
    );
    expect(save()).toBeDisabled();
  });

  it("names the fix for a host whose VM runner can't open KVM", async () => {
    show(fake(backend({ firecracker: { ready: false, reason: "kvm" } })));
    expect(
      await screen.findByText(/deploy\/firecracker\/host-setup\.sh --apply/),
    ).toBeVisible();
  });

  it("saves microVMs with the version read after a confirm, and says what changed", async () => {
    const api = fake(
      backend({
        version: 3,
        firecracker: READY,
        environments: [
          { name: "workstation", display_name: "Workstation", rootfs: "ready" },
          { name: "office", display_name: "Office", rootfs: "missing" },
        ],
      }),
    );
    show(api);
    expect(
      await screen.findByText("This computer is ready for microVMs."),
    ).toBeVisible();
    // An environment without its microVM file system is named; a ready one isn't.
    expect(
      screen.getByText(/^Not ready for microVMs yet: Office\./),
    ).toBeVisible();
    fireEvent.click(
      screen.getByRole("radio", { name: "microVMs (Firecracker)" }),
    );
    fireEvent.click(save());
    const dialog = await screen.findByRole("dialog", {
      name: "Run new workspaces in microVMs (Firecracker)?",
    });
    expect(
      within(dialog).getByText(
        "Existing workspaces keep running where they are. Desktop tasks still use Docker workspaces.",
      ),
    ).toBeVisible();
    // Nothing is destroyed, so the confirm button isn't danger's red (F3 of the 18.4.0 checks), and the body is one
    // paragraph, not a paragraph inside the dialog's own.
    expect(
      within(dialog).getByRole("button", { name: "Save" }),
    ).toHaveAttribute("data-variant", "primary");
    expect(dialog.querySelector("p p")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText(
        "New workspaces now run in microVMs (Firecracker).",
      ),
    ).toBeVisible();
    expect(api.putSandboxBackend).toHaveBeenCalledWith(
      { default: "firecracker", version: 3 },
      expect.any(String),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says a conflicting change in the dialog and reads the choice again", async () => {
    const api = fake(backend({ firecracker: READY }), () =>
      Promise.reject(new ApiError(409, "conflict", "conflict")),
    );
    show(api);
    fireEvent.click(
      await screen.findByRole("radio", { name: "microVMs (Firecracker)" }),
    );
    fireEvent.click(save());
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await within(dialog).findByText(
        "Someone changed this meanwhile. The page shows it now; choose again.",
      ),
    ).toBeVisible();
    expect(api.sandboxBackend).toHaveBeenCalledTimes(2);
  });

  it("builds the environments not ready for microVMs and says what is building and what failed", async () => {
    const api = fake(
      backend({
        firecracker: READY,
        environments: [
          { name: "workstation", display_name: "Workstation", rootfs: "ready" },
          { name: "office", display_name: "Office", rootfs: "missing" },
          { name: "data", display_name: "Data", rootfs: "failed" },
        ],
      }),
    );
    show(api);
    expect(
      await screen.findByText(/^The last build failed for: Data\./),
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Build them now" }));
    expect(
      await screen.findByText(
        "Building the microVM file system for: Office, Data. Each one takes up to a minute.",
      ),
    ).toBeVisible();
    expect(api.buildRootfs).toHaveBeenCalledTimes(1);
    // Nothing left to start: the button goes while they build.
    expect(screen.queryByRole("button", { name: "Build them now" })).toBeNull();
  });

  it("clears a saved choice when the backend the file names is picked, after a confirm; there is no third option", async () => {
    const api = fake(
      backend({
        chosen: "firecracker",
        default: "firecracker",
        version: 2,
        firecracker: READY,
      }),
    );
    show(api);
    const group = await screen.findByRole("radiogroup", {
      name: "Where tasks run",
    });
    // Two options only (the product owner, 1 Dec 2026): no "follow the configuration".
    expect(within(group).getAllByRole("radio")).toHaveLength(2);
    expect(
      screen.queryByRole("button", { name: /default|configuration/i }),
    ).toBeNull();
    fireEvent.click(
      within(group).getByRole("radio", { name: "Docker containers" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Run new workspaces in Docker containers?",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText("New workspaces now run in Docker containers."),
    ).toBeVisible();
    // Docker is what gateway.toml names, so it is saved as no choice: the file decides again.
    expect(api.putSandboxBackend).toHaveBeenCalledWith(
      { default: null, version: 2 },
      expect.any(String),
    );
    // The answer's newer version starts the form again; the confirmation is still said.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(
      screen.getByText("New workspaces now run in Docker containers."),
    ).toBeVisible();
  });

  it("saves the backend the file doesn't name as the choice", async () => {
    const api = fake(backend({ version: 3, firecracker: READY }));
    show(api);
    const group = await screen.findByRole("radiogroup", {
      name: "Where tasks run",
    });
    fireEvent.click(
      within(group).getByRole("radio", { name: "microVMs (Firecracker)" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Run new workspaces in microVMs (Firecracker)?",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await screen.findByText(
      "New workspaces now run in microVMs (Firecracker).",
    );
    expect(api.putSandboxBackend).toHaveBeenCalledWith(
      { default: "firecracker", version: 3 },
      expect.any(String),
    );
  });
});
