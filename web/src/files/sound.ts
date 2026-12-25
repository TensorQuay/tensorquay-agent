/** The endings a sound is known by before it is sent: the agent's own list (crates/tqa-tools/src/sound.rs). */
export const SOUND_NAMES = [
  "wav",
  "mp3",
  "m4a",
  "m4b",
  "ogg",
  "oga",
  "opus",
  "flac",
  "mpga",
  "weba",
  "mka",
  "aac",
  "amr",
  "aif",
  "aiff",
  "caf",
  "wma",
];

/** A sound file, by its name: small on purpose, the message box loads it. The gateway's own answer goes by the bytes. */
export const isSound = (name: string) =>
  SOUND_NAMES.some((ending) => name.toLowerCase().endsWith(`.${ending}`));
