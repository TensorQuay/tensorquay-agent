// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { LANGUAGES } from "../i18n/generated/languages";

const CODES = LANGUAGES.map((entry) => entry.code as string);
const LOCALES = join(__dirname, "../i18n/locales");

function words(code: string): {
  notLive: string;
  reload: string;
  newTab: string;
} {
  const { messages } = JSON.parse(
    readFileSync(join(LOCALES, `${code}.json`), "utf8"),
  ) as { messages: Record<string, string> };
  return {
    notLive: messages["page.notLive"] ?? "",
    reload: messages["page.notLiveReload"] ?? "",
    newTab: messages["page.notLiveNewTab"] ?? "",
  };
}

// WEB-U-643 (18.6.0): what the page that never goes live needs everywhere, checked without the page.
describe("WEB-U-643 the not-live note's words and its one way in", () => {
  it("every catalogue has the three sentences", () => {
    for (const code of CODES) {
      const { notLive, reload, newTab } = words(code);
      expect(notLive, code).toBeTruthy();
      expect(reload, code).toBeTruthy();
      expect(newTab, code).toBeTruthy();
    }
  });

  it("a control waits for the page only through usePageLive", () => {
    // The snapshot pair that tells hydration from the live page: "() => true" on the client. Only live.ts may have it, so
    // every control that waits for the page carries the marker the script looks for.
    const hydration =
      /const \w+ = \(\) => true;|useSyncExternalStore\([^)]*\(\) => true/;
    const found: string[] = [];
    const walk = (folder: string) => {
      for (const entry of readdirSync(folder, { withFileTypes: true })) {
        const path = join(folder, entry.name);
        if (entry.isDirectory()) walk(path);
        else if (
          /\.tsx?$/.test(entry.name) &&
          !/\.test\.tsx?$/.test(entry.name) &&
          !path.endsWith(join("shell", "live.ts")) &&
          hydration.test(readFileSync(path, "utf8"))
        )
          found.push(path.slice(path.indexOf("src")));
      }
    };
    walk(join(__dirname, ".."));
    expect(found).toEqual([]);
  });

  it("the layout's script imports nothing that needs React on the client", () => {
    // live-script.ts runs in the root layout, a Server Component: a module it imports, however deep, may not use React's
    // hooks, or the production build stops (the tests alone don't see that).
    const seen = new Set<string>();
    const reactUsers: string[] = [];
    const visit = (file: string) => {
      if (seen.has(file)) return;
      seen.add(file);
      const text = readFileSync(file, "utf8");
      if (/from "react"|^"use client"/m.test(text))
        reactUsers.push(file.slice(file.indexOf("src")));
      for (const [, path] of text.matchAll(/from "(\.{1,2}\/[^"]+)"/g)) {
        if (!path || path.endsWith(".json")) continue;
        const base = join(file, "..", path);
        const found = [".ts", ".tsx", "/index.ts"]
          .map((end) => base + end)
          .find((candidate) => {
            try {
              readFileSync(candidate);
              return true;
            } catch {
              return false;
            }
          });
        if (found) visit(found);
      }
    };
    visit(join(__dirname, "live-script.ts"));
    expect(reactUsers).toEqual([]);
  });
});
