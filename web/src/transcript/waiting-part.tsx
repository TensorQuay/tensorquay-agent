"use client";

import { Suspense, use, type ComponentProps, type ReactNode } from "react";

import { PanelBoundary } from "../ui/PanelBoundary";
import { failedToLoad } from "../ui/part";

import { preloadWaiting, waitingLoaded } from "./waiting-loader";
import type {
  StopAndSendNow,
  WaitingBlock,
  WaitingOthers,
} from "./WaitingBlock";

// The waiting block and its Stop and send now (WEB-U-645 to 648) load only when something can wait, off the task page's
// first load (WEB-U-014, WEB-U-681). Each is one component from its first showing to its last, always inside the same
// boundary: it draws the loaded module's part, or waits on the one load in flight (the loader keeps its promise). Never
// one element while the code loads and another after, which React would draw anew, losing the focus on its ✕ or a
// removal's busy state (found in review on 21 Dec 2026). A load that fails says so in its place, with Try again; the
// loader has forgotten it, so the try asks again.

/** A load that failed, kept until the boundary has shown it: a new load at each retry would wait for ever. */
let failedLoad: ReturnType<typeof preloadWaiting> | null = null;
/** How often it has failed in a row. */
let failures = 0;

/** The block's module: here at once once loaded, else the load in flight (suspends), or its failure (throws). */
function useWaitingModule() {
  const loaded = waitingLoaded();
  if (loaded) {
    failures = 0;
    return loaded;
  }
  if (failedLoad) return use(failedLoad);
  const load = preloadWaiting();
  load.catch(() => {
    failedLoad = load;
    failures += 1;
    failedToLoad(() => {
      failedLoad = null;
    }, failures);
  });
  return use(load);
}

function Block(props: ComponentProps<typeof WaitingBlock>) {
  const Loaded = useWaitingModule().WaitingBlock;
  return <Loaded {...props} />;
}

function Stop(props: ComponentProps<typeof StopAndSendNow>) {
  const Loaded = useWaitingModule().StopAndSendNow;
  return <Loaded {...props} />;
}

function Others(props: ComponentProps<typeof WaitingOthers>) {
  const Loaded = useWaitingModule().WaitingOthers;
  return <Loaded {...props} />;
}

function Place({ children }: { children: ReactNode }) {
  return (
    <PanelBoundary>
      <Suspense fallback={null}>{children}</Suspense>
    </PanelBoundary>
  );
}

export function WaitingBlockPart(props: ComponentProps<typeof WaitingBlock>) {
  return (
    <Place>
      <Block {...props} />
    </Place>
  );
}

export function WaitingOthersPart(props: ComponentProps<typeof WaitingOthers>) {
  return (
    <Place>
      <Others {...props} />
    </Place>
  );
}

export function StopAndSendNowPart(
  props: ComponentProps<typeof StopAndSendNow>,
) {
  return (
    <Place>
      <Stop {...props} />
    </Place>
  );
}
