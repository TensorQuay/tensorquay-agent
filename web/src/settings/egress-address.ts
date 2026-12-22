/** A web address taken apart for a rule (WEB-U-710): the site it names, its port, and whether anything else is lost. */
export type Site = { host: string; port: number; cut: boolean };

/**
 * The site of a whole http or https address, as copied from a browser; null for anything else, a plain host name
 * included, which stays as it is typed. The rest of the address is only reported as cut: it may hold a secret.
 */
export function siteOf(text: string): Site | null {
  const typed = text.trim();
  if (!/^https?:\/\//i.test(typed) || !URL.canParse(typed)) return null;
  const url = new URL(typed);
  return {
    host: url.hostname.replace(/^\[(.*)\]$/, "$1"),
    port: Number(url.port) || (url.protocol === "http:" ? 80 : 443),
    cut:
      url.pathname !== "/" ||
      url.search !== "" ||
      url.hash !== "" ||
      url.username !== "" ||
      url.password !== "",
  };
}
