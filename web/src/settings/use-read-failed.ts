"use client";

import { useState } from "react";

/**
 * Whether a list's page gives way to "could not be loaded" (WEB-U-624). What is being filled in over the list (`open`)
 * stays when a later read fails. The failure outlives the outage until the list is read again, so closing a form by
 * saving it must not bring it up either: while that next read is on its way the page keeps its list, with what was saved
 * said above it. Once said, the failure stays until a read works, so Try again keeps its place and the focus.
 */
export function useReadFailed(
  list: { isError: boolean; isLoadingError: boolean; isFetching: boolean },
  open: boolean,
): boolean {
  const [said, setSaid] = useState(false);
  const failed =
    list.isLoadingError ||
    (list.isError && !open && (said || !list.isFetching));
  if (failed !== said) setSaid(failed);
  return failed;
}
