import { useEffect, useMemo, useRef } from "react";

import { extension, IMAGE_TYPES } from "./file-kind";

/** An image's bytes as base64, in chunks: a call takes only so many arguments. */
function base64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  for (let start = 0; start < bytes.length; start += 0x8000)
    binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000));
  return btoa(binary);
}

/**
 * A workspace image drawn from its bytes, typed by its extension: the download is octet-stream and never rendered. The
 * query keeps the bytes; each mount makes and revokes its own object URL, so a remount never meets a revoked one. An SVG
 * shows from a data: URL instead: a blob: URL has the page's origin, and an SVG opened from one in a new tab would run its
 * script there, with the session. A data: document has an opaque origin, so even if a browser opens it, its script can't
 * reach this origin or the session: keep SVG off blob: URLs. A small copy (picture-copy.ts) comes as a Blob of its own type,
 * never of an SVG.
 */
export function WorkspacePicture({
  data,
  path,
  alt,
  className,
  onError,
}: {
  data: ArrayBuffer | Blob;
  path: string;
  alt: string;
  className?: string;
  onError?: () => void;
}) {
  const type = IMAGE_TYPES[extension(path)] ?? "application/octet-stream";
  const image = useRef<HTMLImageElement>(null);
  const source = useMemo(
    () =>
      type === "image/svg+xml" && data instanceof ArrayBuffer
        ? `data:${type};base64,${base64(data)}`
        : undefined,
    [data, type],
  );
  useEffect(() => {
    if (source || !image.current) return;
    const url = URL.createObjectURL(
      data instanceof Blob ? data : new Blob([data], { type }),
    );
    image.current.src = url;
    return () => URL.revokeObjectURL(url);
  }, [source, data, type]);
  return (
    // eslint-disable-next-line @next/next/no-img-element -- the workspace's own bytes (blob: or data:); next/image can't serve them
    <img
      ref={image}
      className={className}
      src={source}
      alt={alt}
      decoding="async"
      onError={onError}
    />
  );
}
