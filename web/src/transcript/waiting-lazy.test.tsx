import { existsSync, readFileSync } from "node:fs";
import { dirname, join, normalize } from "node:path";

import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { Composer } from "./Composer";

/** The task page's entries: what its first load is built from. */
const ENTRIES = [
  "src/app/layout.tsx",
  "src/app/(app)/layout.tsx",
  "src/app/(app)/c/[id]/page.tsx",
];

/** A file's static imports (`import ... from`, `export ... from`, `import "..."`), never `import()`. */
function staticImports(file: string): string[] {
  const source = readFileSync(file, "utf8");
  const found = [
    ...source.matchAll(/^\s*(?:import|export)\s[^;]*?\sfrom\s+"([^"]+)"/gm),
    ...source.matchAll(/^\s*import\s+"([^"]+)"/gm),
  ];
  return found
    .filter((match) => !/^\s*import\s+type\s/.test(match[0]))
    .map((match) => match[1] as string)
    .filter((path) => path.startsWith("."));
}

function resolved(from: string, path: string): string | null {
  const base = normalize(join(dirname(from), path));
  for (const candidate of [
    base,
    `${base}.ts`,
    `${base}.tsx`,
    join(base, "index.ts"),
    join(base, "index.tsx"),
  ])
    if (/\.(tsx?|json)$/.test(candidate) && existsSync(candidate))
      return candidate;
  return null;
}

/** Every source file the task page's first load reaches by static imports. */
function firstLoad(): Set<string> {
  const seen = new Set<string>();
  const next = [...ENTRIES];
  while (next.length > 0) {
    const file = next.pop() as string;
    if (seen.has(file) || file.endsWith(".json")) continue;
    seen.add(file);
    for (const path of staticImports(file)) {
      const target = resolved(file, path);
      if (target) next.push(target);
    }
  }
  return seen;
}

// The task page's first scripts (WEB-U-014/015): the waiting block (B1, WEB-U-645 to 650) and its words load only
// when something can wait: a run that works, or a message held. Every other task page never loads them.
describe("WEB-U-681 the waiting block is not part of the task page's first load", () => {
  it("is reached from the task page only through import()", () => {
    const reached = firstLoad();
    expect(
      reached.has("src/transcript/Composer.tsx"),
      "the walk reaches the composer",
    ).toBe(true);
    expect(reached.has("src/transcript/WaitingBlock.tsx")).toBe(false);
    expect(reached.has("src/transcript/WaitingOthers.tsx")).toBe(false);
    expect(reached.has("src/transcript/waiting-catalogue.ts")).toBe(false);
  });

  it("keeps its own words out of the core catalogue", () => {
    const core = JSON.parse(
      readFileSync("src/i18n/generated/en.core.json", "utf8"),
    ) as { messages: Record<string, string> };
    for (const key of [
      "composer.waitingTitle",
      "composer.waitingGoes",
      "composer.waitingGoesHandBack",
      "composer.heldList",
      "composer.waitingFrom",
      "composer.editWaiting",
      "composer.editingWaiting",
      "composer.removeWaiting",
      "composer.queuedOrigin",
      "composer.queuedOriginHandBack",
      "composer.watcherReports",
      "composer.cancelReports",
    ])
      expect(core.messages, key).not.toHaveProperty([key]);
  });

  it("is asked for once the task's run works, so it shows at once when the person sends", async () => {
    // Named at run time, so this file runs where the loader doesn't exist yet (its red commit).
    const loader = "./waiting-loader";
    const { waitingRequested } = (await import(/* @vite-ignore */ loader)) as {
      waitingRequested: () => boolean;
    };
    const props = {
      sandbox: "ready" as const,
      sending: false,
      cancelling: false,
      onSend: () => Promise.resolve(true),
      onStop: () => Promise.resolve(),
    };
    const { rerender } = render(
      <Composer {...props} run={{ id: null, status: "idle" }} />,
    );
    expect(waitingRequested(), "an idle task without a waiting message").toBe(
      false,
    );
    rerender(<Composer {...props} run={{ id: "r-1", status: "running" }} />);
    expect(waitingRequested(), "a running task").toBe(true);
  });

  // A chunk the browser couldn't fetch (a tab open across a deploy): the loader forgets it, a warm-up leaves nothing
  // unhandled, and the next ask tries again and succeeds.
  it("forgets a failed load, leaving no unhandled rejection, and the next ask loads it", async () => {
    const unhandled: unknown[] = [];
    const listen = (reason: unknown) => unhandled.push(reason);
    process.on("unhandledRejection", listen);
    try {
      vi.resetModules();
      vi.doMock("./WaitingBlock", () => {
        throw new Error("chunk failed");
      });
      const failing = await import("./waiting-loader");
      // (vitest wraps a mock factory's throw in its own message.)
      await expect(failing.preloadWaiting()).rejects.toThrow();
      expect(failing.waitingLoaded()).toBeNull();
      failing.warmWaiting();
      await vi.dynamicImportSettled();
      await new Promise((resolve) => setImmediate(resolve));
      expect(unhandled).toEqual([]);
      expect(failing.waitingLoaded()).toBeNull();
      vi.doUnmock("./WaitingBlock");
      vi.resetModules();
      const loader = await import("./waiting-loader");
      await loader.preloadWaiting();
      expect(loader.waitingLoaded()?.WaitingBlock).toBeTypeOf("function");
    } finally {
      process.off("unhandledRejection", listen);
    }
  });

  // Found in review on 21 Dec 2026: drawn first while its code was loading and then from the loaded module, the block
  // changed element type, so React drew it anew: focus on its ✕ went to the box, a removal lost its busy state.
  it("keeps the same block, and its focus, from before its code arrives to after", async () => {
    vi.resetModules();
    const { Composer: Fresh } = await import("./Composer");
    const { defaults, holding, waiting } = await import("../test/waiting");
    const held = holding({ held: [waiting("1", "Also list the slow tests.")] });
    // Shown while its code loads: React retries a part that waits only inside an awaited act (a page has no act).
    let rerender: ReturnType<typeof render>["rerender"] = () => undefined;
    await act(async () => {
      ({ rerender } = render(<Fresh {...defaults} held={held} />));
      await Promise.resolve();
    });
    const shown = await screen.findByRole("region", {
      name: "Waiting to send",
    });
    const remove = within(shown).getByRole("button", {
      name: "Remove: Also list the slow tests.",
    });
    remove.focus();
    rerender(<Fresh {...defaults} held={held} />);
    rerender(<Fresh {...defaults} held={{ ...held }} />);
    expect(
      screen.getByRole("region", { name: "Waiting to send" }),
      "the same block",
    ).toBe(shown);
    expect(shown).toContainElement(remove);
    expect(document.activeElement, "focus stays on the ✕").toBe(remove);
  });

  // A chunk the browser couldn't fetch: the block's place says so, with Try again, and the try loads it.
  it("says in its place that it couldn't load, and Try again loads it", async () => {
    vi.resetModules();
    vi.doMock("./WaitingBlock", () => {
      throw new Error("chunk failed");
    });
    const { Composer: Fresh } = await import("./Composer");
    const { defaults, holding, waiting } = await import("../test/waiting");
    const held = holding({ held: [waiting("1", "Also list the slow tests.")] });
    const loader = await import("./waiting-loader");
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    await act(async () => {
      render(<Fresh {...defaults} held={held} />);
      await loader.preloadWaiting().catch(() => undefined);
    });
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "This panel could not be displayed.",
    );
    expect(screen.getByRole("textbox", { name: "Message" })).toBeVisible();
    vi.doUnmock("./WaitingBlock");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      await loader.preloadWaiting();
    });
    expect(
      await screen.findByRole("region", { name: "Waiting to send" }),
    ).toHaveTextContent("Also list the slow tests.");
  });
});
