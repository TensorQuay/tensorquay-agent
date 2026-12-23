import { useLayoutEffect } from "react";

type Field = HTMLInputElement | HTMLTextAreaElement | null | undefined;

/**
 * Takes over what the page's fields already hold when it goes live: text typed, or filled in by a password manager,
 * while the page's scripts were still on their way (WEB-U-730). A field's state starts empty, and its next redraw
 * would write that over the text. A layout effect runs before that redraw. `fields` answers each field with its
 * state's setter; a field without state keeps its text by itself.
 */
export function useTypedEarly(
  fields: () => readonly (readonly [Field, (text: string) => void])[],
) {
  useLayoutEffect(() => {
    for (const [field, take] of fields()) if (field?.value) take(field.value);
    // Once, as the page goes live: from then on every key press reaches the state by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}
