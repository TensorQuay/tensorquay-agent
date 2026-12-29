import { lazy, Suspense, type ComponentProps } from "react";

import type { ModelRefusal } from "./ModelRefusal";

type Refusal = ComponentProps<typeof ModelRefusal>;

// It comes with what a message's failure needs, which loads with the message: no other task page's first load has it
// (WEB-U-877). Where its code can't load, the refusal's own words stand alone.
const Loaded = lazy(() =>
  import("./left-behind").then(
    ({ ModelRefusal }) => ({ default: ModelRefusal }),
    () => ({ default: ({ words }: Refusal) => words }),
  ),
);

/** Why no task starts with this model (ModelRefusal.tsx). */
export const RefusedModel = (refusal: Refusal) => (
  <Suspense fallback={null}>
    <Loaded {...refusal} />
  </Suspense>
);
