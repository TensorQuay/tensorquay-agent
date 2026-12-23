import { useLayoutEffect, type RefObject } from "react";

/**
 * Takes over what a form's fields already hold when the page goes live: text typed, or filled in by a password
 * manager, while the page's scripts were still on their way (WEB-U-730). The form's state starts empty, and its next
 * redraw would write that over the fields. A layout effect runs before that redraw. `take` maps a field's name to
 * its state's setter; a field without state keeps its text by itself.
 */
export function useTypedEarly(
  form: RefObject<HTMLFormElement | null>,
  take: Record<string, (value: string) => void>,
) {
  useLayoutEffect(() => {
    for (const [name, set] of Object.entries(take)) {
      const typed = form.current?.querySelector<HTMLInputElement>(
        `input[name="${name}"]`,
      )?.value;
      if (typed) set(typed);
    }
    // Once, as the page goes live: from then on every key press reaches the state by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}
