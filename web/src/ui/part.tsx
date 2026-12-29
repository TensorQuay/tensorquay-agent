import { lazy, type ComponentType } from "react";

/** The parts whose code failed to load since the last failure was shown: each is asked for again by its own function. */
const failed = new Set<() => void>();

/**
 * A part of the app whose code loads when it is first drawn (React's `lazy`). React keeps a failed load for good, so
 * one dropped connection hid the part until the page was reloaded (WEB-U-618). Here the part is the one current as it
 * is drawn, and the boundary that shows the failure has the failed ones forgotten: the next drawing (Try again, or
 * opening it again) asks for the code again. Not sooner: React draws a failed part once more before it gives up, and a
 * fresh one there would ask for ever.
 */
export function part<Props extends object>(
  load: () => Promise<ComponentType<Props>>,
): ComponentType<Props> {
  const fresh = () =>
    lazy(() =>
      load().then(
        (component) => ({ default: component }),
        (error: unknown) => {
          failed.add(again);
          throw error;
        },
      ),
    ) as unknown as ComponentType<Props>;
  let Current = fresh();
  const again = () => {
    Current = fresh();
  };
  return function Part(props: Props) {
    return <Current {...props} />;
  };
}

/**
 * A part drawn some other way whose code failed to load (waiting-part.tsx): `again` lets it ask anew, and is called with
 * the others' when the boundary shows the failure.
 */
export function failedToLoad(again: () => void) {
  failed.add(again);
}

/**
 * Forgets the failed loads, so each part is asked for again when it is next drawn (PanelBoundary). Answers whether there
 * was one: its code may be gone for good, as after an upgrade (WEB-U-744).
 */
export function forgetFailedParts(): boolean {
  const any = failed.size > 0;
  for (const again of failed) again();
  failed.clear();
  return any;
}
