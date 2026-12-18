"use client";

import { useEffect, useRef, useState } from "react";

import { ApiError } from "./error";

/**
 * Owns one bounded UI request. What a person asked for goes on when they leave the page, and its answer is told as ever,
 * so what other pages show is refreshed; only what moves the reader asks `left` first (WEB-U-625).
 */
export function useRequest() {
  const active = useRef(false);
  const gone = useRef(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
    };
  }, []);
  async function run<T>(
    request: () => Promise<T>,
  ): Promise<{ ok: true; value: T } | { ok: false; error?: Error }> {
    if (active.current) return { ok: false };
    active.current = true;
    setPending(true);
    setError(null);
    try {
      return { ok: true, value: await request() };
    } catch (cause) {
      const error =
        cause instanceof Error
          ? cause
          : new ApiError(0, "request_failed", "The request failed."); // copy-lint: not user copy
      setError(error);
      return { ok: false, error };
    } finally {
      active.current = false;
      setPending(false);
    }
  }
  return { run, pending, error, left: () => gone.current };
}
