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

// English "Open task" is also a task that is open, and six languages had that in the menu of a channel's agent.
describe("WEB-U-627 an agent's menu opens its task", () => {
  it.each(readdirSync(LOCALES).filter((file) => file !== "en.json"))(
    "in the words of the other button that does, in %s",
    (file) => {
      const messages = words(file);
      expect(messages["channels.openTask"]).toBeTruthy();
      expect(messages["channels.openTask"]).toBe(messages["reads.openTask"]);
    },
  );
});
