import { describe, expect, it } from "vitest";

import { parseAdminApi } from "../../protocol/validate-admin";
import { probeResult, route } from "../../test/routes";

// TEST: WEB-U-933
// A check's result is stored as the route's latest, so a page from before a field of it, still open over an upgrade or after the
// step back, reads that field too: in the check's own answer and in the list of routes. It ignores what it doesn't know
// (ARCHITECTURE §15), as at_v1 is for 18.7.0, and stays strict about the rest.
describe("WEB-U-933 a check's failure with a field this page doesn't know", () => {
  const failed = (extra: object) => {
    const result = probeResult("failed");
    const failure = {
      code: "endpoint_missing",
      status: 405,
      excerpt: "405 Not Allowed",
      ...extra,
    };
    return { ...result, observed: { ...result.observed, failure } };
  };
  const read = (result: ReturnType<typeof failed>) => {
    const { probed_at, observed } = result;
    const probe = { state: "failed", probed_at, observed };
    return [
      () => parseAdminApi({ probe: result }, "RouteProbeResult"),
      () =>
        parseAdminApi(
          { items: [{ ...route("local"), probe }], generation: 1 },
          "AdminRoutes",
        ),
    ] as const;
  };

  it.each([{}, { at_v1: true }, { a_later_field: { of: "any kind" } }])(
    "reads both answers with %j",
    (extra) => {
      const [own, list] = read(failed(extra));
      expect(own().probe.observed.failure).toMatchObject(extra);
      expect(list().items[0]?.probe.observed).toMatchObject({
        failure: extra,
      });
    },
  );

  it("refuses a known field of the wrong kind in the check's own answer", () => {
    const [own] = read(failed({ status: "405" }));
    expect(own).toThrow("Invalid API response");
  });
});
