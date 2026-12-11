// Popup window: listens for `selection-captured` events from Rust, runs the
// engine, and renders either a DictionaryCard or a TranslationCard. Handles
// request cancellation on new selections, Esc / outside-click dismissal,
// copy-to-clipboard, and auto-resizing the native window to content height.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DictionaryCard } from "../components/DictionaryCard";
import { TranslationCard } from "../components/TranslationCard";
import {
  runSelection,
  type ApiConfig,
  type DictionaryEntry,
  type EngineUpdate,
} from "../lib/engine";
import { getCached, makeCacheKey, setCached } from "../lib/cache";

interface SelectionPayload {
  requestId: number;
  text: string;
  context?: string | null;
  rect?: { x: number; y: number; width: number; height: number } | null;
  sourceApp?: string | null;
  method?: string;
}

interface SettingsPayload {
  apiBaseUrl: string;
  apiKey: string;
  modelId: string;
  targetLanguage: string;
}

type ViewState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "dictionary"; entry: Partial<DictionaryEntry>; streaming: boolean; source: string }
  | { status: "translation"; text: string; streaming: boolean; source: string }
  | { status: "error"; message: string };

export function Popup() {
  const [view, setView] = useState<ViewState>({ status: "idle" });
  const [copied, setCopied] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const activeRequestRef = useRef<number>(0);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const configRef = useRef<SettingsPayload | null>(null);

  const dismiss = useCallback(() => {
    abortRef.current?.abort();
    abortRef.current = null;
    invoke("hide_popup").catch(() => {});
    setView({ status: "idle" });
  }, []);

  const loadConfig = useCallback(async (): Promise<SettingsPayload | null> => {
    try {
      const cfg = await invoke<SettingsPayload>("get_settings");
      configRef.current = cfg;
      return cfg;
    } catch {
      return configRef.current;
    }
  }, []);

  const handleSelection = useCallback(
    async (payload: SelectionPayload) => {
      // Cancel any in-flight request for a previous selection.
      abortRef.current?.abort();
      const requestId = payload.requestId;
      activeRequestRef.current = requestId;
      setCopied(false);

      const cfg = await loadConfig();
      if (!cfg || !cfg.apiKey) {
        setView({ status: "error", message: "请先在设置中填写 API Key" });
        return;
      }

      const apiConfig: ApiConfig = {
        baseUrl: cfg.apiBaseUrl,
        apiKey: cfg.apiKey,
        modelId: cfg.modelId,
        targetLanguage: cfg.targetLanguage,
      };

      const cacheKey = makeCacheKey({
        text: payload.text,
        context: payload.context,
        targetLanguage: cfg.targetLanguage,
        modelId: cfg.modelId,
      });
      const cached = getCached(cacheKey);
      if (cached) {
        applyUpdate(cached, payload.text);
        return;
      }

      setView({ status: "loading" });

      const controller = new AbortController();
      abortRef.current = controller;

      const onUpdate = (u: EngineUpdate) => {
        if (activeRequestRef.current !== requestId) return;
        applyUpdate(u, payload.text);
      };

      try {
        const final = await runSelection(
          { text: payload.text, context: payload.context },
          apiConfig,
          onUpdate,
          controller.signal,
        );
        if (activeRequestRef.current === requestId) {
          setCached(cacheKey, final);
        }
      } catch (e) {
        if (activeRequestRef.current !== requestId) return;
        if (e instanceof DOMException && e.name === "AbortError") return;
        setView({
          status: "error",
          message: e instanceof Error ? e.message : String(e),
        });
      }
    },
    [loadConfig],
  );

  const applyUpdate = (u: EngineUpdate, source: string) => {
    if (u.kind === "dictionary") {
      setView({
        status: "dictionary",
        entry: u.entry,
        streaming: !u.done,
        source,
      });
    } else {
      setView({
        status: "translation",
        text: u.text,
        streaming: !u.done,
        source,
      });
    }
  };

  // Subscribe to Rust events.
  useEffect(() => {
    const unlistenSel = listen<SelectionPayload>("selection-captured", (e) => {
      handleSelection(e.payload);
    });
    const unlistenSettings = listen("settings-updated", () => {
      loadConfig();
    });
    loadConfig();
    return () => {
      unlistenSel.then((f) => f());
      unlistenSettings.then((f) => f());
    };
  }, [handleSelection, loadConfig]);

  // Esc to dismiss.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dismiss]);

  // Auto-resize the native popup window to fit content.
  useEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      const h = Math.ceil(el.scrollHeight) + 2;
      const w = Math.ceil(el.scrollWidth) + 2;
      invoke("resize_popup", { width: w, height: h }).catch(() => {});
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [view]);

  const copyText = useCallback(() => {
    let payload = "";
    if (view.status === "dictionary") {
      const e = view.entry;
      payload = [
        e.term,
        e.phonetic,
        e.partOfSpeech,
        e.difficulty,
        e.definition,
        e.sentence,
        e.sentenceTranslation,
      ]
        .filter(Boolean)
        .join("\n");
    } else if (view.status === "translation") {
      payload = view.text;
    }
    if (payload) {
      navigator.clipboard?.writeText(payload).then(
        () => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1200);
        },
        () => {},
      );
    }
  }, [view]);

  const showCopy =
    view.status === "dictionary" || view.status === "translation";

  return (
    <div className="rl-popup" ref={rootRef} data-tauri-drag-region>
      <div className="rl-body">
        {view.status === "loading" && <div className="rl-skeleton">查询中…</div>}
        {view.status === "error" && (
          <div className="rl-error">{view.message}</div>
        )}
        {view.status === "dictionary" && (
          <DictionaryCard entry={view.entry} streaming={view.streaming} />
        )}
        {view.status === "translation" && (
          <TranslationCard
            source={view.source}
            text={view.text}
            streaming={view.streaming}
          />
        )}
      </div>
      {showCopy && (
        <div className="rl-actions">
          <button className="rl-copy" onClick={copyText}>
            {copied ? "已复制" : "复制"}
          </button>
          <button className="rl-close" onClick={dismiss}>
            关闭
          </button>
        </div>
      )}
    </div>
  );
}
