import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it, vi } from "vitest";

import type { MessageKey } from "../i18n/translate";

// WEB-U-609 (18.5.1, WEB-U-014's headroom): what a step did, and why one failed, is worded by five files that only the
// turns' renderers, the tool card and the files panel load. Their copy travels with them, off the task page's first
// load, and each file brings it, so whichever is loaded first never shows a key.
const FILES = [
  "tool-summary",
  "push-failure",
  "host-key-use",
  "team-failure",
  "connector-call",
] as const;
/** Words that files outside the turns' renderers show too (the Desktop's words, the live line, a refused request). */
const SHARED = [
  "tool.computerOther",
  "tool.fallbackText",
  "tool.fallbackTool",
  "tool.aHelper",
  "error.key_use_unrecorded",
];
const messages = (path: string) =>
  (
    JSON.parse(readFileSync(join("src", "i18n", path), "utf8")) as {
      messages: Record<string, string>;
    }
  ).messages;

/** The messages one file names: every quoted key of the reference catalogue in its source. */
function named(file: string): string[] {
  const source = readFileSync(join("src", "transcript", `${file}.ts`), "utf8");
  return Object.keys(messages("locales/en.json")).filter((key) =>
    source.includes(`"${key}"`),
  );
}
const load = (file: (typeof FILES)[number]): Promise<unknown> =>
  ({
    "tool-summary": () => import("./tool-summary"),
    "push-failure": () => import("./push-failure"),
    "host-key-use": () => import("./host-key-use"),
    "team-failure": () => import("./team-failure"),
    "connector-call": () => import("./connector-call"),
  })[file]();

describe("WEB-U-609 the steps' words leave the task page's first load", () => {
  it.each(FILES)("has none of %s.ts's words in the core catalogue", (file) => {
    const keys = named(file);
    expect(keys.length).toBeGreaterThan(5);
    const core = messages("generated/en.core.json");
    expect(keys.filter((key) => key in core && !SHARED.includes(key))).toEqual(
      [],
    );
  });

  it.each(FILES)(
    "gives every word of %s.ts when that file alone has loaded",
    async (file) => {
      vi.resetModules();
      const { english } = await import("../i18n/translate");
      // Not loaded yet, so the key would show: what makes the file's own registration matter.
      const [first = ""] = named(file).filter((key) => !SHARED.includes(key));
      expect(english(first as MessageKey)).toBe(first);
      await load(file);
      expect(
        named(file).filter((key) => english(key as MessageKey) === key),
      ).toEqual([]);
    },
  );

  it("falls back to English, never the key, where a language lacks a step's words", async () => {
    vi.resetModules();
    const { translator } = await import("../i18n/translate");
    const partial = translator("ta", { language: "தமிழ்", messages: {} });
    await load("push-failure");
    expect(partial("activity.pushRejected")).toBe(
      messages("locales/en.json")["activity.pushRejected"],
    );
  });
});
