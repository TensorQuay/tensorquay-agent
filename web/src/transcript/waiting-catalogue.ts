import catalogue from "../i18n/generated/en.waiting.json";
import { addReference } from "../i18n/translate";

// The waiting block's English (a static area, scripts/i18n-areas.mjs): WaitingBlock imports this module, so the copy
// travels in its chunk, loaded only when something can wait; a task page with nothing waiting never loads it
// (WEB-U-681, WEB-U-014).
addReference("waiting", catalogue.messages);
