import { describe, expect, it, vi } from "vitest";

import type { ApiClient } from "./client";
import { keyUses } from "./key-uses";

const loaded = vi.hoisted(() => vi.fn());
vi.mock("../protocol/generated/validators.key-uses", async (original) => {
  loaded();
  return original();
});

/** A client whose server answers `value`. */
const answering = (value: unknown) =>
  ({
    request: (_: string, parse: (value: unknown) => unknown) =>
      Promise.resolve(value).then(parse),
  }) as unknown as ApiClient;

// WEB-U-749 (18.6.3): every task page fetched the code that checks key uses, and most tasks have none.
describe("WEB-U-749 a task without key uses loads nothing to check them", () => {
  it("takes the empty answer as it is, and checks every other", async () => {
    expect(
      await keyUses(answering({ items: [], next: null }), "a", null),
    ).toEqual({ items: [], next: null });
    expect(loaded).not.toHaveBeenCalled();
    for (const wrong of [
      { items: [{}], next: null },
      { items: [], next: 3 },
      { items: [] },
      { items: {}, next: null },
      null,
      [],
    ])
      await expect(keyUses(answering(wrong), "a", null)).rejects.toThrow();
    expect(loaded).toHaveBeenCalledOnce();
  });
});
