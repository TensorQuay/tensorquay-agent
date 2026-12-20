import { useState } from "react";

import { isGone } from "./error";

/**
 * Whether what `id` names is gone for this reader: from the gateway's word for it (`isGone`) until a read shows it
 * again. A read that only fails after that doesn't bring back what the page still holds of it (WEB-U-622, WEB-U-635).
 */
export function useGone(
  id: string,
  read: { error: unknown; isSuccess: boolean },
): boolean {
  const [said, setSaid] = useState<string | null>(null);
  const says = isGone(read.error);
  // Adjusted while rendering: nothing of it is drawn in between.
  if (says && said !== id) setSaid(id);
  else if (read.isSuccess && said === id) setSaid(null);
  return says || (said === id && !read.isSuccess);
}
