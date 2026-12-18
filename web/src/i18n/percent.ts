import { GROUP_SPACE } from "./message";

const formats = new Map<string, Intl.NumberFormat>();

/**
 * Formats a share (0.6) as a whole percentage in its language's own form (WEB-U-614): 60%, or 60 % with a space the line
 * can't break at. Thousands are grouped as formatNumber groups them.
 */
export function formatPercent(share: number, locale: string): string {
  let format = formats.get(locale);
  if (!format) {
    format = new Intl.NumberFormat(locale, {
      style: "percent",
      maximumFractionDigits: 0,
    });
    formats.set(locale, format);
  }
  return format
    .formatToParts(share)
    .map((part) => (part.type === "group" ? GROUP_SPACE : part.value))
    .join("");
}
