import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { showModels } from "../test/models-app";
import { fakeRoutes, probeResult, route } from "../test/routes";

import type { RoutesApi } from "./admin/routes";

/** Replaced by the harness once it renders (showModels). */
const router = vi.hoisted(() => ({ push: vi.fn<(href: string) => void>() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("next/link", async () => {
  const { createElement } = await import("react");
  return {
    default: ({ href, children, ...rest }: Record<string, unknown>) =>
      createElement("a", { href, ...rest }, children as never),
  };
});

const show = (api: RoutesApi) => showModels(api, router);
const row = (name: RegExp) => screen.getByRole("row", { name });

// TEST: WEB-U-559
// The GA check of the published 18.3.2 (2 Dec 2026): a failed check's reason was three clicks away (⋯, Check, Run
// check), and a newcomer whose only route, Ollama at localhost, failed never found it. The failed pill opens the check
// and runs it; New task's notice links here with ?check=<route>, which does the same once and puts the list's own
// address back.
describe("WEB-U-559 a failed check opens its check and runs it", () => {
  const failed = {
    probe: {
      state: "failed" as const,
      probed_at: "2026-12-02T03:00:00Z",
      observed: null,
    },
  };
  const unreachable = probeResult("failed", {
    ok: false,
    failure: {
      code: "unreachable",
      status: null,
      excerpt: null,
      container_host: false,
    },
  });
  const ollama = () =>
    fakeRoutes({
      routes: [
        route("local", {
          display_name: "Local model",
          base_url: "http://localhost:11434/v1",
          ...failed,
        }),
      ],
      probes: { local: unreachable },
    });
  const probes = (routes: ReturnType<typeof fakeRoutes>) =>
    routes.writes.filter(
      (write) => write.fields === undefined && write.version === undefined,
    );

  it("makes the failed pill a button that opens the route's check and runs it once", async () => {
    const routes = ollama();
    show(routes.api);
    await screen.findByRole("table", { name: "Model routes" });
    const pill = within(row(/Local model/)).getByRole("button", {
      name: "Check failed: check Local model again",
    });
    expect(pill).toHaveTextContent("Check failed");
    fireEvent.click(pill);
    const dialog = await screen.findByRole("dialog", {
      name: "Check route Local model",
    });
    expect(
      await within(dialog).findAllByText(
        /Here localhost is the gateway's own container/,
      ),
    ).not.toHaveLength(0);
    expect(probes(routes)).toHaveLength(1);
  });

  it("leaves a verified or out-of-date pill as plain words", async () => {
    const probed = (state: "verified" | "stale") => ({
      probe: { state, probed_at: "2026-12-02T03:00:00Z", observed: null },
    });
    show(
      fakeRoutes({
        routes: [
          route("fast", { display_name: "Fast", ...probed("verified") }),
          route("older", { display_name: "Older", ...probed("stale") }),
        ],
      }).api,
    );
    await screen.findByRole("table", { name: "Model routes" });
    expect(
      within(row(/Fast/)).queryByRole("button", { name: /Verified/ }),
    ).toBeNull();
    expect(
      within(row(/Older/)).queryByRole("button", { name: /out of date/ }),
    ).toBeNull();
  });

  it("opens and runs the check a ?check= link names, once, and puts the list's own address back", async () => {
    window.history.replaceState(null, "", "/settings/models?check=local");
    const routes = ollama();
    show(routes.api);
    const dialog = await screen.findByRole("dialog", {
      name: "Check route Local model",
    });
    await within(dialog).findAllByText(
      /Here localhost is the gateway's own container/,
    );
    expect(probes(routes)).toHaveLength(1);
    expect(window.location.pathname).toBe("/settings/models");
    expect(window.location.search).toBe("");
  });
});
