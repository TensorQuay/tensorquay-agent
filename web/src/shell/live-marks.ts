// The two names the live page and the layout's inline script share. Nothing else here: the script runs in the root
// layout, a Server Component, so this module may not import React (live.ts, which has the hook, re-exports them).

/** On a control that waits for the page: present in the server's first HTML, gone once the page is live. */
export const AWAITS_LIVE = "data-awaits-live";
/** The note the layout's inline script shows when a waiting control never went live (live-script.ts). */
export const NOT_LIVE_ID = "page-not-live";
