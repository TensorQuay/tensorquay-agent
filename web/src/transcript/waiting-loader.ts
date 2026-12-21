type Waiting = typeof import("./WaitingBlock");

let loaded: Waiting | null = null;
let loading: Promise<Waiting> | null = null;
let wanted = false;

/**
 * Loads the waiting block once (WEB-U-681): its code and words are off the task page's first load (WEB-U-014), and the
 * composer draws them in the same pass once they are here. A failed load is forgotten, so the next asks again.
 */
export function preloadWaiting(): Promise<Waiting> {
  loading ??= import("./WaitingBlock").then(
    (module) => {
      loaded = module;
      return module;
    },
    (error: unknown) => {
      loading = null;
      throw error;
    },
  );
  return loading;
}

/** The block's code, once it is here. */
export function waitingLoaded(): Waiting | null {
  return loaded;
}

/**
 * Something can wait now (the task's run works, or a message is held): the block's code starts loading, so the block
 * shows at once when the person sends. A head start only: the composer's lazy part loads it if this one failed.
 */
export function warmWaiting(): void {
  wanted = true;
  preloadWaiting().catch(() => undefined);
}

/** Whether the composer has asked for the block (WEB-U-681's test). */
export function waitingRequested(): boolean {
  return wanted;
}
