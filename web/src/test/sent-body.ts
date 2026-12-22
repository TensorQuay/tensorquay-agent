/**
 * A request's JSON body without the time zone that goes with every message (WEB-U-720), for the tests that are about
 * the rest of it.
 */
export function sentBody(body: BodyInit | null | undefined): unknown {
  if (typeof body !== "string") throw new Error("Expected a JSON body");
  const value = JSON.parse(body) as Record<string, unknown>;
  delete value.time_zone;
  return value;
}
