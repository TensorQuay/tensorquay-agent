import catalogue from "../i18n/generated/en.sound.json";
import { addReference } from "../i18n/translate";

// The line about a sound file and the task's model (a static area, scripts/i18n-areas.mjs): only a box with one loads it.
addReference("sound", catalogue.messages);
