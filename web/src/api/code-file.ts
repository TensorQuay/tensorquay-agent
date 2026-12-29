/** A notice of a failure waits for the answer, so not for longer than this. */
const ANSWER_MS = 3_000;

/**
 * Whether the server says that the code file `error` names is gone, as after an upgrade. A line that dropped for a moment
 * is none: the file is there, or nothing answers within 3 seconds, and trying again helps (WEB-E2E-181).
 */
export function codeFileGone(error: Error): Promise<boolean> {
  // Only what a file's name can hold, up to its ending: a message may put it in brackets or quotes, or end after it.
  const file = /static\/chunks\/[\w./~-]+\.(?:js|css)/.exec(error.message)?.[0];
  return file
    ? Promise.race([
        fetch(`/_next/${file}`, { method: "HEAD", cache: "no-store" }).then(
          ({ status }) => status === 404,
          () => false,
        ),
        new Promise<boolean>((resolve) =>
          setTimeout(() => resolve(false), ANSWER_MS),
        ),
      ])
    : Promise.resolve(false);
}
