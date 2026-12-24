/** A sound file, by its name: small on purpose, the message box loads it. The gateway's own answer goes by the bytes. */
export const isSound = (name: string) =>
  /\.(og[ga]|opus|mp3|wav|m4a|flac)$/i.test(name);
