import type { QueryClient } from "@tanstack/react-query";
import { act } from "@testing-library/react";

/**
 * Reads again what the page shows, as a browser does when its reader comes back to the window, and waits until the
 * outcome is drawn: the query client tells the page about it only on a later turn, so a check made at once would still
 * see the page as it was, whatever the page does next. A read that is tried again after a pause (WEB-U-641) counts from
 * its first failure: the page shows that outcome until the next try.
 */
export async function readAgain(
  cache: QueryClient,
  queryKey?: readonly unknown[],
) {
  await act(async () => {
    const filter = queryKey ? { queryKey } : {};
    let over = false;
    void cache.refetchQueries(filter).then(() => (over = true));
    const unanswered = () =>
      cache
        .getQueryCache()
        .findAll({ ...filter, fetchStatus: "fetching" })
        .some((query) => query.state.fetchFailureCount === 0);
    while (!over && unanswered())
      await new Promise((resolve) => setTimeout(resolve, 5));
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}
