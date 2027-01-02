import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";

import {
  ENVIRONMENTS_KEY,
  type SandboxBackend,
  type SandboxBackendApi,
} from "./admin/templates";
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
  return cache;
}
/** The page reads the choice again, and it can't be read. */
async function unreachable(cache: QueryClient, api: ReturnType<typeof fake>) {
  api.sandboxBackend.mockClear();
  api.sandboxBackend.mockRejectedValueOnce(
    new ApiError(502, "invalid_response", "x"),
  );
  await act(async () => {
    await cache.refetchQueries();
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
  expect(api.sandboxBackend).toHaveBeenCalledOnce();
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
        "Building the microVM file system for: Office, Data. Each one takes a few minutes.",
      ),
    ).toBeVisible();
    expect(api.buildRootfs).toHaveBeenCalledTimes(1);
    // Nothing left to start: the button goes while they build.
    expect(screen.queryByRole("button", { name: "Build them now" })).toBeNull();
  });

  // WEB-U-631: after an upgrade the gateway builds the file systems by itself as it starts. A page opened a moment
  // before that went on saying "Not ready" for as long as it stayed open, and offered to build what was built.
  it("says by itself that an environment is ready once the gateway has built it", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const at = (rootfs: "missing" | "building" | "ready") =>
        backend({
          firecracker: READY,
          environments: [{ name: "minimal", display_name: "Minimal", rootfs }],
        });
      const api = fake(at("missing"));
      show(api);
      const waiting = await screen.findByText(
        /^Not ready for microVMs yet: Minimal\./,
      );
      api.sandboxBackend.mockResolvedValue(at("building"));
      await act(() => vi.advanceTimersByTimeAsync(10_000));
      expect(waiting).not.toBeInTheDocument();
      expect(
        screen.getByText(/^Building the microVM file system for: Minimal\./),
      ).toBeVisible();
      api.sandboxBackend.mockResolvedValue(at("ready"));
      await act(() => vi.advanceTimersByTimeAsync(5_000));
      expect(screen.queryByText(/Minimal/)).toBeNull();
      // All ready: the page asks no more.
      const asked = api.sandboxBackend.mock.calls.length;
      await act(() => vi.advanceTimersByTimeAsync(60_000));
      expect(api.sandboxBackend).toHaveBeenCalledTimes(asked);
    } finally {
      vi.useRealTimers();
    }
  });

  // WEB-U-912: at a build's end the gateway checks its environment again, so the list above is read again too.
  it.each(["ready", "failed"] as const)(
    "has the environments read again when a build ends: %s",
    async (end) => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      try {
        const at = (rootfs: "building" | "ready" | "failed") =>
          backend({
            firecracker: READY,
            environments: [
              { name: "minimal", display_name: "Minimal", rootfs },
            ],
          });
        const api = fake(at("building"));
        const cache = show(api);
        await screen.findByText(/^Building the microVM file system for:/);
        const again = vi.spyOn(cache, "invalidateQueries");
        await act(() => vi.advanceTimersByTimeAsync(5_000));
        expect(again).not.toHaveBeenCalled();
        api.sandboxBackend.mockResolvedValue(at(end));
        await act(() => vi.advanceTimersByTimeAsync(5_000));
        expect(again).toHaveBeenCalledExactlyOnceWith({
          queryKey: ENVIRONMENTS_KEY,
        });
      } finally {
        vi.useRealTimers();
      }
    },
  );

  it("goes on asking after a build that failed only if another one waits", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const api = fake(
        backend({
          firecracker: READY,
          environments: [
            { name: "data", display_name: "Data", rootfs: "failed" },
          ],
        }),
      );
      show(api);
      await screen.findByText(/^The last build failed for: Data\./);
      await act(() => vi.advanceTimersByTimeAsync(60_000));
      expect(api.sandboxBackend).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("asks once on a computer that can't run microVMs", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const api = fake(
        backend({
          environments: [
            { name: "minimal", display_name: "Minimal", rootfs: "missing" },
          ],
        }),
      );
      show(api);
      await screen.findByRole("radio", { name: "Docker containers" });
      await act(() => vi.advanceTimersByTimeAsync(60_000));
      expect(api.sandboxBackend).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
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

// Found in review on 16 Dec 2026: the page reads the choice again every few seconds while an environment waits or builds,
// and one failed read, as while the gateway restarts, took the choice just made and its question away.
describe("WEB-U-633 a choice not yet saved", () => {
  const FAILED = "Couldn't read where tasks run.";
  it("stays with its question while the choice can't be read again, and is saved then", async () => {
    const api = fake(backend({ version: 3, firecracker: READY }));
    const cache = show(api);
    const microvms = await screen.findByRole("radio", {
      name: "microVMs (Firecracker)",
    });
    fireEvent.click(microvms);
    await unreachable(cache, api);
    expect(screen.getByRole("radio", { name: "microVMs (Firecracker)" })).toBe(
      microvms,
    );
    expect(microvms).toBeChecked();
    expect(screen.queryByText(FAILED)).toBeNull();
    fireEvent.click(save());
    const dialog = screen.getByRole("dialog");
    await unreachable(cache, api);
    expect(screen.getByRole("dialog")).toBe(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await vi.waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    expect(api.putSandboxBackend).toHaveBeenCalledWith(
      { default: "firecracker", version: 3 },
      expect.any(String),
    );
    expect(
      screen.getByRole("radio", { name: "microVMs (Firecracker)" }),
    ).toBeChecked();
    expect(save()).toBeDisabled();
  });

  it("with nothing chosen, the section says that it couldn't be read, and Try again reads it", async () => {
    const api = fake(backend({ firecracker: READY }));
    const cache = show(api);
    await screen.findByRole("radio", { name: "Docker containers" });
    await unreachable(cache, api);
    expect(screen.getByText(FAILED)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(
      await screen.findByRole("radio", { name: "Docker containers" }),
    ).toBeChecked();
  });

  it("gives way to a newer choice that somebody else saved", async () => {
    const api = fake(backend({ version: 3, firecracker: READY }));
    const cache = show(api);
    fireEvent.click(
      await screen.findByRole("radio", { name: "microVMs (Firecracker)" }),
    );
    await api.putSandboxBackend({ default: null, version: 3 }, "theirs");
    await act(async () => {
      await cache.refetchQueries();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(
      screen.getByRole("radio", { name: "Docker containers" }),
    ).toBeChecked();
  });
});
