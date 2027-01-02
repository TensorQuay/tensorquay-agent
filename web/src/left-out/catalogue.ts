import catalogue from "../i18n/generated/en.left-out.json";
import { addReference } from "../i18n/translate";

// What a task's page says of a left-out part (ADR-0048; a static area, scripts/i18n-areas.mjs): the fold, the question
// before it and a refusal's advice, each loaded when it first shows, off every page's first scripts (WEB-U-014).
addReference("left-out", catalogue.messages);
