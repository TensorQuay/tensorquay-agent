/**
 * A connector tool's name, `mcp.<connector>.<tool>` (ADR-0031): split at the first two dots only, since the tool
 * part is the remote server's own name and may hold dots. Null for any other tool.
 */
export function connectorName(
  name: string,
): { connector: string; tool: string } | null {
  const match = /^mcp\.([^.]+)\.(.+)$/.exec(name);
  return match?.[1] && match[2]
    ? { connector: match[1], tool: match[2] }
    : null;
}
