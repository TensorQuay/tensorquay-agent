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

// The notice told the person to delete files, which no page of theirs can do: only the agent can.
describe("WEB-U-872 a full workspace's notice says to ask the agent", () => {
  it.each(readdirSync(LOCALES))(
    "in the words of the notice for one past its quota, in %s",
    (file) => {
      const messages = words(file);
      // What follows the first sentence, without its full stop; Thai has a space between sentences.
      const asks = (messages["notice.workspaceFull"] ?? "")
        .replace(/^.*?(?:[.。]\s*|แล้ว )/u, "")
        .replace(/[.。]$/u, "")
        .toLowerCase();
      expect(asks.length).toBeGreaterThan(5);
      expect(messages["quota.workspaceStopped"]?.toLowerCase()).toContain(asks);
    },
  );
});
