import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

const LOCALES = join(import.meta.dirname, "locales");
const copy = (language: string) =>
  (
    JSON.parse(readFileSync(join(LOCALES, `${language}.json`), "utf8")) as {
      messages: Record<string, string>;
    }
  ).messages;

/** "Set here" as it says where a value came from: it was set, nobody is asked to set it. */
const SET_HERE: Record<string, string> = {
  en: "Set here",
  es: "Establecido aquí",
  fr: "Définie ici",
  ja: "ここで設定済み",
  ko: "여기서 설정됨",
  ms: "Ditetapkan di sini",
  ta: "இங்கே அமைக்கப்பட்டது",
  th: "ตั้งค่าไว้ที่นี่",
  vi: "Đã đặt tại đây",
  "zh-Hans": "已在此设置",
};
/** What an "Added here" that is an order would say, in the languages whose verb has no other sign of the past. */
const ORDERS: Record<string, readonly string[]> = {
  ja: ["ここで追加", "ここに追加"],
  th: ["เพิ่มที่นี่"],
  "zh-Hans": ["在此添加"],
};

// WEB-U-801 (F197, 25 Dec 2026): beside a value these words say where it came from. As an order they send a person looking
// for something to press.
describe("WEB-U-801 where a value came from is a state, never an order", () => {
  it.each(Object.entries(SET_HERE))("%s: %s", (language, words) => {
    expect(copy(language)["limits.setHere"]).toBe(words);
  });

  it.each(Object.entries(ORDERS))("%s: Added here", (language, orders) => {
    const states = Object.entries(copy(language)).filter(([key]) =>
      key.endsWith(".addedHere"),
    );
    expect(states.length).toBeGreaterThan(3);
    for (const [key, words] of states) expect(orders, key).not.toContain(words);
  });
});
