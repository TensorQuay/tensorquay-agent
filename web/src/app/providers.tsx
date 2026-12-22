"use client";

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Suspense, useEffect, useState, type ReactNode } from "react";

import { I18nProvider } from "../i18n/I18nProvider";
import { usePageLive } from "../shell/live";
import { PanelBoundary } from "../ui/PanelBoundary";
import { part } from "../ui/part";
import { wakeUnsent } from "../unsent/boxes";

export default function Providers({
  children,
}: Readonly<{ children: ReactNode }>) {
  const [queryClient] = useState(() => new QueryClient());
  // A text kept for a message box goes after 12 hours, also in a tab left on sign-in.
  useEffect(() => wakeUnsent(), []);
  // Until the root is live, a hidden mark: a page whose own script never arrived then gets the layout's note, whatever
  // its controls (WEB-U-643).
  const { ready, mark } = usePageLive();

  return (
    <QueryClientProvider client={queryClient}>
      <I18nProvider>{children}</I18nProvider>
      {ready ? null : <span hidden {...mark} />}
    </QueryClientProvider>
  );
}

// The 404 page, loaded only when an address has no page. Next puts the root not-found into every page's error boundary:
// imported directly, the page and the sign-in copy it shows cost the conversation page 4.6 KiB, and even a lazy loader
// in its own file was a 442 B script on every page (WEB-U-014/015's budget, 16h). Here the loader rides in the
// providers' script, which every page loads anyway.
const NotFoundPage = part(() =>
  import("../shell/NotFoundPage").then(({ NotFoundPage }) => NotFoundPage),
);

export function NotFound() {
  return (
    <PanelBoundary>
      <Suspense fallback={null}>
        <NotFoundPage />
      </Suspense>
    </PanelBoundary>
  );
}
