/** The shape the gateway takes (GW-I-570): a zone's IANA name, never a path. */
const NAME = /^[A-Za-z][A-Za-z0-9_+-]*(\/[A-Za-z0-9_+-]+){0,2}$/;

/**
 * The person's time zone as their browser names it, so that the agent knows what day it is where they are
 * (WEB-U-720). Nothing when the browser doesn't know, or gives something that isn't a name: the message goes without.
 */
export function timeZone(): string | undefined {
  const name: string | undefined =
    Intl.DateTimeFormat().resolvedOptions().timeZone;
  return name && name !== "Etc/Unknown" && name.length <= 64 && NAME.test(name)
    ? name
    : undefined;
}
