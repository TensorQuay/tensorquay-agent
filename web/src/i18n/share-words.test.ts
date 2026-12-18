import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

const LOCALES = join("src", "i18n", "locales");
const words = (file: string) =>
  (
    JSON.parse(readFileSync(join(LOCALES, file), "utf8")) as {
      messages: Record<string, string>;
    }
  ).messages;

// The Usage table's "Share" is a part of the whole; eight languages had the button's word there, "to share" a workspace.
describe("WEB-U-615 the share of the use isn't the button that shares", () => {
  it.each(readdirSync(LOCALES).filter((file) => file !== "en.json"))(
    "has a word of its own in %s",
    (file) => {
      const messages = words(file);
      expect(messages["usage.share"]).toBeTruthy();
      expect(messages["usage.share"]).not.toBe(messages["workspaces.share"]);
    },
  );
});
