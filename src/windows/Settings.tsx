// Settings window: edit the OpenAI-compatible endpoint, key, model, target
// language, auto-select toggle, trigger delay, and global shortcut, plus a
// connectivity test. The API key is stored by Rust via the OS keyring; it is
// only sent to the backend on save and never persisted in plain settings JSON.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { testConnection, listModels, type ApiConfig } from "../lib/engine";

interface Settings {
  apiBaseUrl: string;
  apiKey: string;
  modelId: string;
  targetLanguage: string;
  autoSelectEnabled: boolean;
  triggerDelayMs: number;
  globalShortcut: string;
}

const LANGUAGES = [
  "Simplified Chinese",
  "Traditional Chinese",
  "English",
  "Japanese",
  "Korean",
  "French",
  "German",
  "Spanish",
];

export function Settings() {
  const [s, setS] = useState<Settings | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<string | null>(null);
  const [savedAt, setSavedAt] = useState<number | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [fetchingModels, setFetchingModels] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const shortcutRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    invoke<Settings>("get_settings")
      .then((cfg) => setS({ ...cfg }))
      .catch(() => {
        setS({
          apiBaseUrl: "https://api.openai.com/v1",
          apiKey: "",
          modelId: "gpt-4o-mini",
          targetLanguage: "Simplified Chinese",
          autoSelectEnabled: true,
          triggerDelayMs: 220,
          globalShortcut: "Alt+Q",
        });
      });
  }, []);

  if (!s) return <div className="rl-settings">加载中…</div>;

  const update = <K extends keyof Settings>(k: K, v: Settings[K]) =>
    setS((prev) => (prev ? { ...prev, [k]: v } : prev));

  const save = async () => {
    setSaving(true);
    try {
      await invoke("save_settings_cmd", { payload: s });
      setSavedAt(Date.now());
      setTimeout(() => setSavedAt(null), 1500);
    } finally {
      setSaving(false);
    }
  };

  const runTest = async () => {
    setTesting(true);
    setTestResult(null);
    const cfg: ApiConfig = {
      baseUrl: s.apiBaseUrl,
      apiKey: s.apiKey,
      targetLanguage: s.targetLanguage,
      modelId: s.modelId,
    };
    const err = await testConnection(cfg);
    setTestResult(err === null ? "ok" : err);
    setTesting(false);
  };

  const fetchModels = async () => {
    setFetchingModels(true);
    setModelsError(null);
    const { models: ids, error } = await listModels({
      baseUrl: s.apiBaseUrl,
      apiKey: s.apiKey,
    });
    setModels(ids);
    setModelsError(error);
    // Auto-select the first model if none is set yet.
    if (ids.length > 0 && !ids.includes(s.modelId)) {
      update("modelId", ids[0]);
    }
    setFetchingModels(false);
  };

  // Capture a shortcut combo from keypress.
  const captureShortcut = (e: React.KeyboardEvent<HTMLInputElement>) => {
    e.preventDefault();
    const mods: string[] = [];
    if (e.ctrlKey) mods.push("Ctrl");
    if (e.altKey) mods.push("Alt");
    if (e.shiftKey) mods.push("Shift");
    if (e.metaKey) mods.push("Super");
    const key = e.key;
    if (["Control", "Alt", "Shift", "Meta"].includes(key)) return;
    const named = key.length === 1 ? key.toUpperCase() : key;
    update("globalShortcut", [...mods, named].join("+"));
  };

  return (
    <div className="rl-settings">
      <h1>Read Lite 设置</h1>

      <label className="rl-field">
        <span>API Base URL</span>
        <input
          type="text"
          value={s.apiBaseUrl}
          placeholder="https://api.openai.com/v1"
          onChange={(e) => update("apiBaseUrl", e.target.value)}
        />
      </label>

      <label className="rl-field">
        <span>API Key</span>
        <input
          type="password"
          value={s.apiKey}
          placeholder="sk-..."
          onChange={(e) => update("apiKey", e.target.value)}
        />
      </label>

      <label className="rl-field">
        <span>Model ID</span>
        <div className="rl-model-row">
          <input
            type="text"
            list="rl-model-list"
            value={s.modelId}
            placeholder="gpt-4o-mini"
            onChange={(e) => update("modelId", e.target.value)}
          />
          <button
            type="button"
            onClick={fetchModels}
            disabled={fetchingModels}
          >
            {fetchingModels ? "获取中…" : "获取模型"}
          </button>
          <datalist id="rl-model-list">
            {models.map((m) => (
              <option key={m} value={m} />
            ))}
          </datalist>
        </div>
        {modelsError && <small className="rl-test-err">{modelsError}</small>}
        {!modelsError && models.length > 0 && (
          <small className="rl-hint">已获取 {models.length} 个模型，点输入框可选择</small>
        )}
      </label>

      <label className="rl-field">
        <span>目标语言</span>
        <select
          value={s.targetLanguage}
          onChange={(e) => update("targetLanguage", e.target.value)}
        >
          {LANGUAGES.map((l) => (
            <option key={l} value={l}>
              {l}
            </option>
          ))}
        </select>
      </label>

      <label className="rl-field rl-row">
        <span>自动划词</span>
        <input
          type="checkbox"
          checked={s.autoSelectEnabled}
          onChange={(e) => update("autoSelectEnabled", e.target.checked)}
        />
      </label>

      <label className="rl-field">
        <span>触发延迟 (ms)：{s.triggerDelayMs}</span>
        <input
          type="range"
          min={60}
          max={800}
          step={20}
          value={s.triggerDelayMs}
          onChange={(e) => update("triggerDelayMs", Number(e.target.value))}
        />
      </label>

      <label className="rl-field">
        <span>全局快捷键</span>
        <input
          ref={shortcutRef}
          type="text"
          readOnly
          value={s.globalShortcut}
          onKeyDown={captureShortcut}
          placeholder="点击后按下组合键"
        />
      </label>

      <div className="rl-settings-actions">
        <button onClick={runTest} disabled={testing}>
          {testing ? "测试中…" : "测试连通性"}
        </button>
        <button className="rl-primary" onClick={save} disabled={saving}>
          {saving ? "保存中…" : savedAt ? "已保存" : "保存"}
        </button>
      </div>

      {testResult !== null && (
        <div className={testResult === "ok" ? "rl-test-ok" : "rl-test-err"}>
          {testResult === "ok" ? "连接成功 ✓" : `连接失败：${testResult}`}
        </div>
      )}
    </div>
  );
}
