/** The gateway's longest search text (GW-I-119, GW-I-121): longer is refused. */
const SEARCH_MAX = 100;

/** What was typed as the search text to send: trimmed, and of a longer paste its first 100 characters. */
export function searchText(typed: string): string {
  return Array.from(typed.trim()).slice(0, SEARCH_MAX).join("");
}
