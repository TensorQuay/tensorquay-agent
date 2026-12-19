import { createElement } from "react";

import { unsent, type OpenBox } from "./boxes";
import { FilesLost } from "./FilesLost";
import { dropUnsent, returned, settleUnsent, sweepUnsent } from "./store";

export { dropFirst, keepBox, keepOpen, keepUnsent, returnText } from "./store";

/**
 * Drops what is over its time, and puts a person's kept text back in its box, if one asks; it leaves the storage only
 * once the box holds it.
 */
export function restoreUnsent(box?: OpenBox): void {
  if (!box) sweepUnsent();
  if (!box?.account || !unsent.boxes.has(box) || box.changed) return;
  const { name } = box;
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
  // The person has begun another: theirs stays.
  if (box.text) {
    dropUnsent(name);
    return;
  }
  if (one.mode) box.setMode?.(one.mode);
  if (one.files) box.showLost(createElement(FilesLost));
  if (!one.text) {
    dropUnsent(name);
    return;
  }
  let held = false;
  box.changed = () => {
    if (box.text === one.text) {
      if (!held) settleUnsent(name, one);
      held = true;
    } else if (held || box.text) {
      dropUnsent(name);
      box.changed = undefined;
    }
  };
  box.setText(one.text);
}
