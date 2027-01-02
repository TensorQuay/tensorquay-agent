/*
 * Makes a picture's small copy away from the page's own thread (picture-copy.ts): there each step made the page wait, up
 * to a fifth of a second while several pictures came at once on a slow processor.
 */

/** A picture, with the box its copy has to fit in, in pixels. */
export type CopyAsked = {
  id: number;
  picture: Blob;
  box: { width: number; height: number };
};
/** Null where the browser can't make a copy, or none smaller. */
export type CopyMade = { id: number; copy: Blob | null };

/** The copy, its transparency kept. */
export async function smallCopy({
  picture,
  box,
}: Omit<CopyAsked, "id">): Promise<Blob | null> {
  try {
    const whole = await createImageBitmap(picture);
    const { width, height } = whole;
    const scale = Math.min(1, box.width / width, box.height / height);
    const size = {
      width: Math.max(1, Math.round(width * scale)),
      height: Math.max(1, Math.round(height * scale)),
    };
    const small = await createImageBitmap(whole, {
      resizeWidth: size.width,
      resizeHeight: size.height,
      resizeQuality: "high",
    });
    whole.close();
    const canvas = new OffscreenCanvas(size.width, size.height);
    canvas.getContext("2d")?.drawImage(small, 0, 0);
    small.close();
    // A browser that writes no WebP writes a PNG instead: both keep what is see-through.
    const copy = await canvas.convertToBlob({
      type: "image/webp",
      quality: 0.9,
    });
    return copy.size > 0 && copy.size < picture.size ? copy : null;
  } catch {
    return null;
  }
}

addEventListener("message", ({ data }: MessageEvent<CopyAsked>) => {
  void smallCopy(data).then((copy) => {
    (postMessage as (made: CopyMade) => void)({ id: data.id, copy });
  });
});
