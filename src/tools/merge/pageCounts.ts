import { useEffect, useState } from "react";
import { api } from "../../lib/api";

// Page counts are fetched lazily, in batches, and cached for the session.
const cache = new Map<string, number | null>();
const pending = new Set<string>();

export function usePageCounts(paths: string[]): Map<string, number | null> {
  const [, bump] = useState(0);
  useEffect(() => {
    const missing = paths.filter((p) => !cache.has(p) && !pending.has(p));
    if (!missing.length) return;
    missing.forEach((p) => pending.add(p));
    let live = true;
    api
      .pageCounts(missing)
      .then((counts) => missing.forEach((p, i) => cache.set(p, counts[i] ?? null)))
      .catch(() => missing.forEach((p) => cache.set(p, null)))
      .finally(() => {
        missing.forEach((p) => pending.delete(p));
        if (live) bump((n) => n + 1);
      });
    return () => {
      live = false;
    };
  }, [paths]);
  return cache;
}
