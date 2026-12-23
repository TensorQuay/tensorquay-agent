import { useLayoutEffect } from "react";

type Field = HTMLInputElement | HTMLTextAreaElement | null | undefined;

/** Reached with Back or Forward: the browser filled the fields as they were left, maybe by somebody else. */
const broughtBack = () =>
  performance
    .getEntriesByType("navigation")
    .some((entry) => "type" in entry && entry.type === "back_forward");

/**
 * Takes over what the page's fields already hold when it goes live: text typed, or filled in by a password manager,
 * while the page's scripts were still on their way (WEB-U-730). A field's state starts empty, and its next redraw
 * would write that over the text. A layout effect runs before that redraw. `fields` answers each field with its
 * state's setter; a field without state keeps its text by itself.
 *
 * After Back or Forward nobody can tell typed text from what the browser put there, in WebKit even with
 * `autocomplete="off"`, and it may be the words of the person who was signed in before: it goes (WEB-U-731).
 */
export function useTypedEarly(
  fields: () => readonly (readonly [Field, (text: string) => void])[],
) {
  useLayoutEffect(() => {
    for (const [field, take] of fields()) {
      if (!field?.value) continue;
      if (broughtBack()) field.value = "";
      else take(field.value);
    }
    // Once, as the page goes live: from then on every key press reaches the state by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}
