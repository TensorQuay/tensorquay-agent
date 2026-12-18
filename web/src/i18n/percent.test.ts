import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { formatPercent } from "./percent";

// Percentages built in code: the Usage page wrote "60%" in French too, the team's end note "60 %" in every language, with
// a space the line could break at.
describe("WEB-U-614 a percentage in its language's own form", () => {
  it.each([
    ["en", "60%"],
    ["es", "60\u00a0%"],
    ["fr", "60\u00a0%"],
    ["ja", "60%"],
    ["ko", "60%"],
    ["ms", "60%"],
    ["ta", "60%"],
    ["th", "60%"],
    ["vi", "60%"],
    ["zh-Hans", "60%"],
  ])("writes 60 percent in %s", (locale, shown) => {
    expect(formatPercent(0.6, locale)).toBe(shown);
  });

  it("rounds to a whole percent and groups thousands as every number here", () => {
    expect(formatPercent(0, "en")).toBe("0%");
    expect(formatPercent(0.004, "en")).toBe("0%");
    expect(formatPercent(0.825, "en")).toBe("83%");
    expect(formatPercent(0.285, "en")).toBe("29%");
    expect(formatPercent(12.5, "en")).toBe("1\u202f250%");
    expect(formatPercent(12.5, "fr")).toBe("1\u202f250\u00a0%");
  });
});

const LOCALES = join("src", "i18n", "locales");
/** What stands between a number and its percent sign in `locale`: nothing, or a space that the line can't break at. */
const gapIn = (locale: string) =>
  new Intl.NumberFormat(locale, { style: "percent" })
    .formatToParts(0.6)
    .filter((part) => part.type === "literal")
    .map((part) => part.value.replace("\u202f", "\u00a0"))
    .join("");
/** The keys of the texts in which a percent sign stands otherwise. */
const wrong = (messages: Record<string, string>, locale: string) =>
  Object.keys(messages).filter((key) =>
    [...(messages[key] ?? "").matchAll(/(\s*)%/g)].some(
      ([, gap]) => gap?.replace("\u202f", "\u00a0") !== gapIn(locale),
    ),
  );

// One team's strip read "48%" from the code and "38 %" from the catalogue (decided on 16 Dec 2026).
describe("WEB-U-614 the catalogue's own percentages", () => {
  it.each(
    readdirSync(LOCALES)
      .filter((file) => file.endsWith(".json"))
      .map((file) => file.replace(".json", "")),
  )("stand as Intl writes them in %s", (locale) => {
    const { messages } = JSON.parse(
      readFileSync(join(LOCALES, `${locale}.json`), "utf8"),
    ) as { messages: Record<string, string> };
    expect(
      Object.values(messages).filter((text) => text.includes("%")).length,
    ).toBeGreaterThan(0);
    expect(wrong(messages, locale)).toEqual([]);
  });

  it("names each text that breaks the rule", () => {
    const texts = {
      none: "{a}%",
      ordinary: "{a} %",
      held: "{a}\u00a0%",
      narrow: "{a}\u202f%",
      second: "{a}%, {b} %",
      number: "{a, number} % used",
    };
    expect(wrong(texts, "en")).toEqual([
      "ordinary",
      "held",
      "narrow",
      "second",
      "number",
    ]);
    expect(wrong(texts, "fr")).toEqual([
      "none",
      "ordinary",
      "second",
      "number",
    ]);
  });
});
