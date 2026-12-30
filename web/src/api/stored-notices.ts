import type { ScreenNotices } from "../protocol/generated/api";
import "../protocol/generated/validators.screen-notices";
import { newerCause, parseApi, record } from "../protocol/validate";

/*
 * How a desktop task's stored screen notices are checked: loaded with their first read (screen-notices.ts), off a task page's
 * first scripts (WEB-U-472, WEB-U-014).
 */

/**
 * A stored list's notices with a cause newer than this page (WEB-U-682): `checked` to validate, with known values in
 * their place, and `kept` to use, each such notice a neutral end. Both are the value itself when there is none.
 */
function newerCauses(value: unknown): {
  checked: unknown;
  kept: unknown;
} {
  if (!record(value) || !Array.isArray(value.items))
    return { checked: value, kept: value };
  const items: unknown[] = value.items;
  const causes = items.map((item) => (record(item) ? newerCause(item) : null));
  return {
    checked: {
      ...value,
      items: items.map((item, at) => causes[at]?.checked ?? item),
    },
    kept: {
      ...value,
      items: items.map((item, at) => causes[at]?.kept ?? item),
    },
  };
}

/**
 * The stored list, validated: a hand-back cause newer than this page reads as a neutral end, never a refused list
 * (WEB-U-682).
 */
export function decodeScreenNotices(value: unknown): ScreenNotices {
  const { checked, kept } = newerCauses(value);
  parseApi(checked, "ScreenNotices");
  return kept as ScreenNotices;
}
