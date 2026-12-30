import type { TurnView } from "../transcript/present";
import { argument } from "../transcript/tool-results";

import type { Read } from "./go-back";

/**
 * A page's address without its query, its fragment and any name and password, as the line to the agent has it
 * (tqa-context `address`): by its text alone, so one that no browser could open loses them too.
 */
const address = (url: string): string =>
  (url.split(/[?#]/)[0] ?? "").replace(/^([^/]*:\/\/)[^/]*@/, "$1");

/**
 * The files and pages whose content came in with the last whole step of each of these turns that the provider refused: what
 * the refused requests added (ADR-0048, section 11; the gateway's line to the agent, `seam`, names the same). Of a command
 * only that there was one: it is often written with the very words that were refused.
 */
export function justRead(
  turns: readonly Pick<TurnView, "failure" | "lastCalls">[],
): Read {
  const calls = turns
    .filter(({ failure }) => failure === "refused")
    .flatMap(({ lastCalls }) => lastCalls)
    .filter(({ status }) => status === "ok");
  const names = calls.flatMap((tool) => {
    const name =
      tool.name === "read_file"
        ? argument(tool, "path")
        : tool.name === "fetch_url"
          ? argument(tool, "url")
          : null;
    if (typeof name !== "string") return [];
    return [tool.name === "fetch_url" ? address(name) : name];
  });
  return {
    names: [...new Set(names)].slice(0, 10),
    command: calls.some(({ name }) => name === "shell"),
  };
}

/** It in one list, a command's output last; empty when there is nothing. */
export const listed = ({ names, command }: Read, output: string): string =>
  (command ? [...names, output] : names).join(", ");
