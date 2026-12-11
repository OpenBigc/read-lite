# Read-Lite: 全平台 AI 划词翻译工具

## 一、项目目标

本项目旨在开发一个轻量、开源、系统级的翻译软件，支持 Android、Windows、macOS。核心体验是：选中文字，自动弹出翻译结果，不打断阅读，无需依赖浏览器插件，实现全应用全局使用。

## 二、核心功能

### 1. 划词查词
选中单词或短语时，自动获取其所在段落作为上下文，调用大模型，展示：
- 单词原形、音标、词性、CEFR 难度。
- 当前语境下的精准释义。
- 单词所在的完整原句及中文翻译，且目标单词与对应释义加粗。
- 记忆技巧及搭配等信息。

### 2. 划句翻译
选中长文本时，自动判断进入翻译模式，以悬浮卡片流式展示结果。

### 3. 交互体验
- 双击、长按或拖动选中文字后自动触发。
- 弹窗靠近选区，不抢焦点，流式输出。
- 点击外部或按 Esc 关闭，无常驻悬浮球。

## 三、跨平台实现
- **Android**: 利用 AccessibilityService 监听选区，使用悬浮层展示。
- **Windows**: 使用 UI Automation 获取选区与上下文，利用非激活式悬浮窗。
- **macOS**: 使用 Accessibility API 获取选区，利用非激活式浮窗。

## 四、大模型与技术要求
- 支持 OpenAI Compatible API (Base URL, Key, Model ID)。
- 采用 Tauri + Rust + React (桌面端) 及 Kotlin 原生 (Android)。
- 最小化依赖，无需本地模型或大型词库，不打广告。

## 五、项目范围 (排除项)
- 不做 OCR、截图翻译。
- 不做全文翻译、漫画/视频翻译。
- 不做生词本、Anki、账号同步等功能。

## 六、开发与运行

### 环境要求
- Node.js ≥ 20、pnpm ≥ 9
- Rust stable 工具链（edition 2024，需 Rust ≥ 1.85）
- Windows：WebView2 Runtime（Win10/11 一般已内置）

### 开发模式
```bash
pnpm install
pnpm tauri dev
```

### 构建发行版
```bash
pnpm tauri build
```

### 首次使用
1. 启动后若未配置 API Key，会自动打开设置窗口（也可从托盘图标打开）。
2. 填写 `API Base URL`、`API Key`、`Model ID`，选择目标语言，点击“测试连通性”确认可用后保存。
3. 在任意应用中选中文字即可自动弹出翻译；也可用全局快捷键（默认 `Alt+Q`）手动触发当前选区。

## 七、架构

翻译核心逻辑（Prompt、分类、流式解析、缓存）用 TypeScript 编写，跨平台共用；各平台只各自实现"系统级取词 + 上下文获取 + 悬浮窗"。

### 前端（`src/`，共用核心）
- `src/lib/classify.ts` — `isLookupTerm()` / `classifySelection()`：根据词数、CJK 字符数、句末标点自动判定"词典模式"或"翻译模式"，无需用户手动切换。
- `src/lib/prompts.ts` — 移植自 Read Frog（GPLv3）的词典 Prompt（含有上下文 / 无上下文两套）与翻译 Prompt；结构化输出协议含 `termInSentence` / `termTranslation`，用于原句与译文的对应加粗。
- `src/lib/engine.ts` — `runSelection()`：一次 OpenAI 兼容流式请求同时完成语境释义、原句翻译与对应标记；plain fetch 解析 SSE，支持 `AbortSignal` 取消；`testConnection()` 做连通性测试。
- `src/lib/partial-json.ts` — 容错 JSON 解析，边流式边补全未闭合的字符串/数组/对象，支持流式渲染。
- `src/lib/cache.ts` — 上下文感知 LRU 缓存，key 含 选区 + 上下文哈希 + 目标语言 + 模型，避免同词在不同语境下错误复用释义。
- `src/components/DictionaryCard.tsx` / `TranslationCard.tsx` — 卡片展示，原句与译文按 span 精确加粗。
- `src/windows/Popup.tsx` / `Settings.tsx` — 悬浮窗与设置窗（单前端 bundle 以 `?window=` 区分）。

### 桌面后端（`src-tauri/`，Rust）
- `src/selection/mod.rs` — 平台无关的取词数据结构、敏感应用过滤（密码管理器等永不取词）、选区/上下文归一化（去零宽字符、折叠空白、围绕选区截断）。
- `src/selection/windows_capture.rs` — Windows UI Automation 取词：优先 `TextPattern2`/`TextPattern` 拿选区与所在段落，退化到 `ValuePattern`，再退化到"保存并恢复剪贴板的模拟复制"兜底。
- `src/selection/macos_capture.rs` — macOS Accessibility API 取词（零依赖 FFI，跳过 `AXSecureTextField`）。
- `src/selection/input_hook.rs` — 低层鼠标/键盘钩子：双击/拖动选区手势检测、防抖、Esc / 外部点击关闭。
- `src/window_utils.rs` — 非激活式（`WS_EX_NOACTIVATE`）悬浮窗，靠近选区定位、越界翻转、贴合显示器。
- `src/settings.rs` — 配置持久化（非密钥存 JSON），API Key 存入操作系统钥匙串（keyring）。
- `src/lib.rs` — AppState、Tauri 命令、托盘菜单、全局快捷键、选区→事件派发。
- `src/bin/probe_selection.rs` — 取词能力探针，用于在各应用中验证选区/上下文获取。

## 八、测试

- 纯逻辑单测：分类、容错 JSON、缓存、加粗映射（见 `src/lib`，Node 自测脚本）。
- 引擎集成测试：对一个 mock OpenAI 兼容流式服务跑词典流式、翻译流式、连通性、上下文缓存、取消等 15 项断言。
- Rust 单测：`cargo test`（敏感应用识别、选区/上下文归一化）。

## 九、当前状态

- ✅ Windows 取词（UIA / ValuePattern / 剪贴板兜底）、悬浮窗、设置、托盘、全局快捷键
- ✅ 共用翻译核心（词典 / 翻译自动分流、流式、缓存、取消、安全降级）
- ✅ macOS 取词骨架（Accessibility FFI）
- ⏳ macOS 悬浮窗与剪贴板兜底、Android（AccessibilityService + `ACTION_PROCESS_TEXT`）待完善

## 致谢与许可

词典 Prompt、结构化输出与卡片设计移植自 [Read Frog](https://github.com/OpenBigc/read-frog)（GPLv3）。本项目遵循 **GPL-3.0** 开源协议（见 `LICENSE`）。
