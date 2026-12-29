/**
 * Whether a key is for an input method (Chinese, Japanese, Korean), not for the page: its Enter takes the characters, its
 * Esc gives them up. Safari ends the composition before it tells of the key, so there `isComposing` is false already, and
 * only the key code 229 says whose key it was.
 */
export function forInputMethod(
  event: Pick<KeyboardEvent, "isComposing" | "keyCode">,
): boolean {
  return event.isComposing || event.keyCode === 229;
}
