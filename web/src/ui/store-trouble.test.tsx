import { readFileSync, readdirSync } from "node:fs";

import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ApiError, failure } from "../api/error";

import { ErrorMessage } from "./ErrorMessage";

const WORDS = {
  unreachable:
    "The server can't reach its database. An administrator can check that it is running; the install guide's part “When the database stops” says how.",
  disk_full:
    "The server's database has no disk space left. An administrator can free space; the database then starts again by itself within a minute or two.",
  newer_database:
    "The server's database belongs to a newer release. An administrator can start that release again, or restore the backup made before the upgrade.",
  slow:
    "The server's database is taking too long to answer. Please try again shortly.",
} as const;

const KEYS = [
  "store.unreachable",
  "store.diskFull",
  "store.newerDatabase",
  "store.slow",
];

// WEB-U-672 (the database-stops design, D6; found in review on 21 Dec 2026): while the database is gone every page that
// can do nothing else said "Something went wrong. Please try again. Try again in 1 s." It now says why, from the
// answer's reason, with no countdown: the wait is the database's, not a second's.
describe("WEB-U-672 a 503 store_unavailable says why, by its reason", () => {
  it("keeps the answer's reason", async () => {
    const error = await failure(503, new Headers({ "retry-after": "1" }), {
      error: {
        code: "store_unavailable",
        message: "event or account store is unavailable",
        retryable: true,
        reason: "disk_full",
      },
    });
    expect(error.code).toBe("store_unavailable");
    expect(error.reason).toBe("disk_full");
  });

  it.each(Object.entries(WORDS))(
    "says %s in its words, with no countdown",
    (reason, words) => {
      render(
        <ErrorMessage
          error={
            new ApiError(
              503,
              "store_unavailable",
              "event or account store is unavailable",
              1,
              [],
              undefined,
              reason as keyof typeof WORDS,
            )
          }
        />,
      );
      const alert = screen.getByRole("alert");
      expect(alert).toHaveTextContent(words);
      expect(alert).not.toHaveTextContent(/Try again in/);
    },
  );

  it("says a store_unavailable with no reason (an older server) as unreachable", () => {
    render(
      <ErrorMessage
        error={new ApiError(503, "store_unavailable", "unavailable", 1)}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(WORDS.unreachable);
  });

  it("has the words in all ten languages", () => {
    const files = readdirSync("src/i18n/locales").filter((file) =>
      file.endsWith(".json"),
    );
    expect(files).toHaveLength(10);
    const english = JSON.parse(
      readFileSync("src/i18n/locales/en.json", "utf8"),
    ) as { messages: Record<string, string> };
    for (const file of files) {
      const { messages } = JSON.parse(
        readFileSync(`src/i18n/locales/${file}`, "utf8"),
      ) as { messages: Record<string, string> };
      for (const key of KEYS) {
        expect(messages[key], `${file} ${key}`).toBeTruthy();
        if (file !== "en.json")
          expect(messages[key], `${file} ${key}`).not.toBe(
            english.messages[key],
          );
      }
    }
  });
});
