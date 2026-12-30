import catalogue from "../i18n/generated/en.shown.json";
import { addReference } from "../i18n/translate";

// The English of the files an answer shows (a static area, scripts/i18n-areas.mjs): ShownFiles imports this module, so
// the copy travels in its chunk, loaded only with an answer that names a file (WEB-U-014).
addReference("shown", catalogue.messages);
