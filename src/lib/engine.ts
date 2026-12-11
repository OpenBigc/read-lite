// Core translation engine: a single OpenAI-compatible streaming request that
// either returns a contextual dictionary entry (one JSON object) or a streamed
// plain translation. Uses plain fetch + ReadableStream SSE parsing so no heavy
// SDK is bundled. Supports cancellation via AbortSignal and a small
// context-aware LRU cache.

import { classifySelection, type SelectionMode } from "./classify";
import { parsePartialJson } from "./partial-json";
import { httpFetch } from "./http";
import {
  DICTIONARY_SYSTEM_PROMPT,
  DICTIONARY_NO_CONTEXT_SYSTEM_PROMPT,
  TRANSLATE_SYSTEM_PROMPT,
  fillTemplate,
} from "./prompts";

export interface ApiConfig {
  baseUrl: string;
  apiKey: string;
  modelId: string;
  targetLanguage: string;
}

export interface TermSpan {
  text: string;
}

export interface DictionaryEntry {
  term: string;
  phonetic: string;
  partOfSpeech: string;
  definition: string;
  sentence: string;
  termInSentence: TermSpan[];
  sentenceTranslation: string;
  termTranslation: TermSpan[];
  memoryTips: string[];
  difficulty: string;
}

export type EngineUpdate =
  | { kind: "dictionary"; mode: "dictionary"; entry: Partial<DictionaryEntry>; done: boolean }
  | { kind: "translation"; mode: "translation"; text: string; done: boolean };

export interface EngineInput {
  text: string;
  context?: string | null;
}

const MAX_CONTEXT_CHARS = 2000;

function normalizeBaseUrl(baseUrl: string): string {
  return baseUrl.replace(/\/+$/, "");
}

function chatCompletionsUrl(baseUrl: string): string {
  const base = normalizeBaseUrl(baseUrl);
  // Allow users to pass a full endpoint or a base; append the standard path.
  if (/\/chat\/completions$/.test(base)) return base;
  return `${base}/chat/completions`;
}

function modelsUrl(baseUrl: string): string {
  // Derive the /models endpoint from whatever the user typed as the base.
  let base = normalizeBaseUrl(baseUrl).replace(/\/chat\/completions$/, "");
  return `${base}/models`;
}

function buildMessages(
  mode: SelectionMode,
  input: EngineInput,
  config: ApiConfig,
): { role: string; content: string }[] {
  const target = config.targetLanguage || "Simplified Chinese";
  const context = (input.context ?? "").trim().slice(0, MAX_CONTEXT_CHARS);

  if (mode === "dictionary") {
    const hasContext = context.length > 0 && context !== input.text.trim();
    const system = fillTemplate(
      hasContext ? DICTIONARY_SYSTEM_PROMPT : DICTIONARY_NO_CONTEXT_SYSTEM_PROMPT,
      { targetLanguage: target },
    );
    const user = hasContext
      ? `Selection: ${input.text}\nParagraphs: ${context}\nTarget language: ${target}`
      : `Selection: ${input.text}\nTarget language: ${target}`;
    return [
      { role: "system", content: system },
      { role: "user", content: user },
    ];
  }

  const system = fillTemplate(TRANSLATE_SYSTEM_PROMPT, { targetLanguage: target });
  const user = input.text;
  return [
    { role: "system", content: system },
    { role: "user", content: user },
  ];
}

/**
 * Run a selection through the engine, streaming updates to `onUpdate`.
 * Resolves with the final update when the stream completes.
 */
export async function runSelection(
  input: EngineInput,
  config: ApiConfig,
  onUpdate: (u: EngineUpdate) => void,
  signal?: AbortSignal,
): Promise<EngineUpdate> {
  const mode = classifySelection(input.text);
  const messages = buildMessages(mode, input, config);

  const baseBody = {
    model: config.modelId,
    messages,
    stream: true,
    temperature: mode === "dictionary" ? 0.2 : 0.3,
  };

  const post = (body: object) =>
    httpFetch(chatCompletionsUrl(config.baseUrl), {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${config.apiKey}`,
      },
      body: JSON.stringify(body),
      signal,
    });

  let res = await post(
    mode === "dictionary"
      ? { ...baseBody, response_format: { type: "json_object" } }
      : baseBody,
  );
  // Some OpenAI-compatible providers reject response_format; retry without it.
  // The prompt alone still asks for a bare JSON object.
  if (mode === "dictionary" && (res.status === 400 || res.status === 422)) {
    await safeText(res);
    res = await post(baseBody);
  }

  if (!res.ok || !res.body) {
    const errText = await safeText(res);
    throw new Error(
      `API error ${res.status}: ${errText || res.statusText || "unknown error"}`,
    );
  }

  let accumulated = "";
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";

  const emit = (done: boolean) => {
    if (mode === "dictionary") {
      const entry = (parsePartialJson<Partial<DictionaryEntry>>(accumulated) ?? {}) as Partial<DictionaryEntry>;
      onUpdate({ kind: "dictionary", mode, entry, done });
    } else {
      onUpdate({ kind: "translation", mode, text: accumulated, done });
    }
  };

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });

      const lines = buffer.split("\n");
      buffer = lines.pop() ?? "";
      for (const raw of lines) {
        const line = raw.trim();
        if (!line || !line.startsWith("data:")) continue;
        const data = line.slice(5).trim();
        if (data === "[DONE]") continue;
        try {
          const json = JSON.parse(data);
          const delta: string =
            json?.choices?.[0]?.delta?.content ??
            json?.choices?.[0]?.message?.content ??
            "";
          if (delta) {
            accumulated += delta;
            emit(false);
          }
        } catch {
          // ignore keep-alive / partial frames
        }
      }
    }
  } finally {
    reader.releaseLock?.();
  }

  emit(true);

  if (mode === "dictionary") {
    const entry = (parsePartialJson<Partial<DictionaryEntry>>(accumulated) ?? {}) as Partial<DictionaryEntry>;
    return { kind: "dictionary", mode, entry, done: true };
  }
  return { kind: "translation", mode, text: accumulated, done: true };
}

async function safeText(res: Response): Promise<string> {
  try {
    const t = await res.text();
    return t.slice(0, 500);
  } catch {
    return "";
  }
}

/** Connectivity test: a tiny non-streaming request. Returns an error string or null on success. */
export async function testConnection(config: ApiConfig): Promise<string | null> {
  try {
    const res = await httpFetch(chatCompletionsUrl(config.baseUrl), {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${config.apiKey}`,
      },
      body: JSON.stringify({
        model: config.modelId,
        messages: [{ role: "user", content: "ping" }],
        max_tokens: 1,
        stream: false,
      }),
    });
    if (!res.ok) {
      return `HTTP ${res.status}: ${(await safeText(res)) || res.statusText}`;
    }
    return null;
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

export interface ModelListResult {
  models: string[];
  error: string | null;
}

/**
 * Fetch the available model IDs from the OpenAI-compatible `/models` endpoint.
 * Returns a sorted id list, or an error string when the request fails.
 */
export async function listModels(
  config: Pick<ApiConfig, "baseUrl" | "apiKey">,
): Promise<ModelListResult> {
  try {
    const res = await httpFetch(modelsUrl(config.baseUrl), {
      method: "GET",
      headers: {
        Authorization: `Bearer ${config.apiKey}`,
      },
    });
    if (!res.ok) {
      return {
        models: [],
        error: `HTTP ${res.status}: ${(await safeText(res)) || res.statusText}`,
      };
    }
    const json = (await res.json()) as unknown;
    const ids = extractModelIds(json);
    if (ids.length === 0) {
      return { models: [], error: "响应中没有找到模型列表" };
    }
    return { models: ids, error: null };
  } catch (e) {
    return { models: [], error: e instanceof Error ? e.message : String(e) };
  }
}

function extractModelIds(json: unknown): string[] {
  // Standard OpenAI shape: { data: [{ id }] }. Some providers return a bare
  // array or { models: [...] }.
  const root = json as { data?: unknown; models?: unknown };
  const arr = Array.isArray(json)
    ? json
    : Array.isArray(root?.data)
      ? root.data
      : Array.isArray(root?.models)
        ? root.models
        : [];
  const ids = arr
    .map((m) =>
      typeof m === "string"
        ? m
        : m && typeof m === "object" && typeof (m as { id?: unknown }).id === "string"
          ? (m as { id: string }).id
          : null,
    )
    .filter((x): x is string => !!x);
  return Array.from(new Set(ids)).sort((a, b) => a.localeCompare(b));
}
