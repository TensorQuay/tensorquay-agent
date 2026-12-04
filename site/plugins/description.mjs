// A page's description (its meta tag and link previews) is its first paragraph of prose, without the HTML comments
// that name a section's tests, so the pages need no front matter of their own.
export function describe(content) {
  const prose = content
    .replace(/<!--[\s\S]*?-->/g, "")
    .split(/\n\s*\n/)
    .map((block) => block.trim())
    .find((block) => block && !/^(#|\||>|```|~~~|-|\*|\d+\.|<|!\[)/.test(block));
  if (!prose) return undefined;
  const plain = prose
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[*_`]/g, "")
    .replace(/\s+/g, " ")
    .trim();
  if (plain.length <= 200) return plain;
  const cut = plain.slice(0, 200);
  return `${cut.slice(0, cut.lastIndexOf(" "))}…`;
}

export async function parseFrontMatter(params) {
  const result = await params.defaultParseFrontMatter(params);
  if (!result.frontMatter.description) {
    const description = describe(result.content);
    if (description) result.frontMatter.description = description;
  }
  return result;
}
