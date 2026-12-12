import catalogue from "../i18n/generated/en.watchers.json";
import { addReference } from "../i18n/translate";

// The watchers' bar's English (a static area, scripts/i18n-areas.mjs): WatchersBar imports this module, so the copy
// travels in its chunk, loaded only while the task has a running watcher; a task page without one never loads it
// (ADR-0042, WEB-U-014).
addReference("watchers", catalogue.messages);
