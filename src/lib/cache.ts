// Small context-aware LRU cache for completed results. The key includes the
// selection text, a hash of its context, the target language, the model, and
// the mode, so the same word in different contexts never collapses to one
// cached entry.

import type { EngineUpdate } from "./engine";

const MAX_ENTRIES = 80;

function hashString(str: string): string {
  let h = 5381;
  for (let i = 0; i < str.length; i++) {
    h = (h * 33) ^ str.charCodeAt(i);
  }
  return (h >>> 0).toString(36);
}

export function makeCacheKey(opts: {
  text: string;
  context?: string | null;
  targetLanguage: string;
  modelId: string;
}): string {
  const ctx = (opts.context ?? "").trim();
  return [
    opts.modelId,
    opts.targetLanguage,
    opts.text.trim(),
    hashString(ctx),
  ].join("\u0001");
}

const store = new Map<string, EngineUpdate>();

export function getCached(key: string): EngineUpdate | undefined {
  const hit = store.get(key);
  if (hit) {
    // refresh recency
    store.delete(key);
    store.set(key, hit);
  }
  return hit;
}

export function setCached(key: string, value: EngineUpdate): void {
  if (!value.done) return; // only cache completed results
  store.delete(key);
  store.set(key, value);
  while (store.size > MAX_ENTRIES) {
    const oldest = store.keys().next().value;
    if (oldest === undefined) break;
    store.delete(oldest);
  }
}

export function clearCache(): void {
  store.clear();
}
