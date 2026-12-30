import catalogue from "../i18n/generated/en.refused.json";
import { addReference } from "../i18n/translate";

// Why a site was refused to a task's command (a static area, scripts/i18n-areas.mjs): only a task with one loads it.
addReference("refused", catalogue.messages);
