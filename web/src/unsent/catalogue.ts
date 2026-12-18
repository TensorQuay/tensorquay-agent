import catalogue from "../i18n/generated/en.unsent.json";
import { addReference } from "../i18n/translate";

// The line about files that weren't kept (a static area, scripts/i18n-areas.mjs): only a box that had some loads it.
addReference("unsent", catalogue.messages);
