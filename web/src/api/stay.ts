const holding = new Set<symbol>();

/**
 * Keeps this page where it is while a part of it holds something a person would lose by leaving (WEB-U-779: the desktop
 * they have control of): a request answered 401 then doesn't lead to sign-in. Returns what ends it.
 */
export function stay(): () => void {
  const mine = Symbol();
  holding.add(mine);
  return () => {
    holding.delete(mine);
  };
}

/** Whether a part of the page asks it to stay now. */
export const stays = () => holding.size > 0;
