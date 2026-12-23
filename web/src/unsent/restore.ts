import { createElement } from "react";

import { unsent, type OpenBox } from "./boxes";
import { FilesLost } from "./FilesLost";
import {
  dropUnsent,
  inputMethodBusy,
  returned,
  setBefore,
  settleUnsent,
  sweepUnsent,
} from "./store";

export { dropFirst, keepBox, keepOpen, keepUnsent, returnText } from "./store";

/**
 * Drops what is over its time, and puts a person's kept text back in its box, if one asks; it leaves the storage only
 * once the box holds it.
 */
export function restoreUnsent(box?: OpenBox): void {
  if (!box) sweepUnsent();
  if (!box?.account || !unsent.boxes.has(box) || box.changed) return;
  const { name } = box;
  box.waits = false;
  const one = sweepUnsent(box.account).get(name) ?? returned.get(name);
  if (!one) return;
  // A message is on its way, as in a task started in this window until its history is here: the text waits for it.
  if (box.sending !== null) {
    box.changed = () => {
      if (box.sending !== null) return;
      box.changed = undefined;
      restoreUnsent(box);
    };
    return;
  }
  const now = box.text;
  const { early } = box;
  // The person has begun another: theirs stays.
  if (now && early === undefined) {
    dropUnsent(name);
    return;
  }
  // They began it while the box still looked empty, not knowing of this one: both stay, this one first (WEB-U-731).
  if (now && inputMethodBusy()) {
    box.waits = true;
    setTimeout(() => restoreUnsent(box), 100);
    return;
  }
  box.early = undefined;
  if (one.mode) box.setMode?.(one.mode);
  if (one.files) box.showLost(createElement(FilesLost));
  // Nothing to put back, or the browser did so itself.
  if (!one.text || early?.startsWith(one.text)) {
    dropUnsent(name);
    return;
  }
  const text = now ? `${one.text}\n\n${now}` : one.text;
  let held = false;
  box.changed = () => {
    if (box.text === text) {
      if (!held) settleUnsent(name, { ...one, text });
      held = true;
    } else if (held || box.text !== now) {
      dropUnsent(name);
      box.changed = undefined;
    }
  };
  setBefore(box, now, text);
}
