// Remembers which fields of a document were password inputs, so that a page's "Show" button doesn't uncover one in a
// saved screen (TOOL-U-186). It runs in a world of its own beside the page's, which the page can neither see nor
// change, and keeps no field's text. `tqaOnce()` answers the fields that show a password as text now:
// - one that was a password input itself;
// - one that came into sight as a password input went out of it, with the same name or id, or in the same place.
// A closed shadow root is out of its reach.
(() => {
  if (globalThis.tqaOnce) return;
  /** How long after a password input has gone another field may still take its place. */
  const REPLACED_MS = 2_000;
  /** How much of the old field's place the new one has to cover. */
  const SAME_PLACE = 0.25;
  const NO_TEXT = new Set(
    'button checkbox color file hidden image radio range reset submit'.split(' '),
  );
  const once = new WeakSet();
  const watched = new WeakSet();
  /** What was in sight at the last look, and the password fields that have gone since, each with what was then. */
  let last = [];
  let gone = [];

  const isPassword = (field) => field.type === 'password';
  const fields = (root) =>
    [...root.querySelectorAll('*')].flatMap((one) => {
      if (one.shadowRoot) {
        watch(one.shadowRoot);
        return fields(one.shadowRoot);
      }
      return one instanceof HTMLInputElement && !NO_TEXT.has(one.type) ? [one] : [];
    });
  const inSight = (field) => {
    const { left, top, width, height } = field.getBoundingClientRect();
    if (!width || !height) return [];
    if (isPassword(field)) once.add(field);
    const place = { left: left + scrollX, top: top + scrollY, width, height };
    return [{ field, name: field.name, id: field.id, place }];
  };
  /** The part of one's place that another covers. */
  const covered = (one, other) => {
    const across =
      Math.min(one.left + one.width, other.left + other.width) - Math.max(one.left, other.left);
    const down =
      Math.min(one.top + one.height, other.top + other.height) - Math.max(one.top, other.top);
    return across > 0 && down > 0 ? (across * down) / (one.width * one.height) : 0;
  };
  /** Whether a new field is the one that has gone: a page that draws its whole form anew brings the others too. */
  const replaces = (fresh, now, { was, before }) => {
    if ((fresh.name && fresh.name === was.name) || (fresh.id && fresh.id === was.id)) return true;
    const known = before.some(
      ({ field, name, id }) =>
        field !== was.field &&
        ((fresh.name && fresh.name === name) || (fresh.id && fresh.id === id)),
    );
    if (known) return false;
    if (now.length === before.length && now.indexOf(fresh) === before.indexOf(was)) return true;
    const share = covered(was.place, fresh.place);
    return (
      share >= SAME_PLACE &&
      before.every((one) => one === was || covered(one.place, fresh.place) <= share)
    );
  };
  const look = () => {
    const now = fields(document).flatMap(inSight);
    const at = performance.now();
    const before = last;
    for (const was of before)
      if (once.has(was.field) && !now.some(({ field }) => field === was.field))
        gone.push({ was, before, at });
    gone = gone.filter((one) => at - one.at < REPLACED_MS);
    for (const fresh of now)
      if (
        !before.some(({ field }) => field === fresh.field) &&
        gone.some((one) => replaces(fresh, now, one))
      )
        once.add(fresh.field);
    last = now;
    return now.map(({ field }) => field).filter((field) => once.has(field) && !isPassword(field));
  };

  const holds = (nodes, what) =>
    [...nodes].some(
      (node) => node instanceof Element && (node.matches(what) || node.querySelector(what)),
    );
  function watch(root) {
    if (watched.has(root)) return;
    watched.add(root);
    new MutationObserver((changes) => {
      let wanted = false;
      for (const { type, target, oldValue, addedNodes, removedNodes } of changes) {
        if (type === 'attributes') {
          if (/^password$/i.test(oldValue)) once.add(target);
        } else if (last.some(({ field }) => once.has(field)) || gone.length > 0) {
          wanted ||= holds(addedNodes, 'input') || holds(removedNodes, 'input');
        } else wanted ||= holds(addedNodes, 'input[type="password" i]');
      }
      if (wanted) look();
    }).observe(root, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['type'],
      attributeOldValue: true,
    });
  }

  watch(document);
  look();
  // Before each press, and as a field gets the focus or its first letter: what a page changes next is seen as a change.
  for (const kind of ['load', 'pointerdown', 'focusin']) addEventListener(kind, look, true);
  addEventListener(
    'keydown',
    ({ key }) => {
      if (key === 'Enter' || key === ' ') look();
    },
    true,
  );
  addEventListener(
    'input',
    (event) => {
      const field = event.composedPath()[0];
      if (field instanceof HTMLInputElement && isPassword(field) && !once.has(field)) look();
    },
    true,
  );
  globalThis.tqaOnce = look;
})();
