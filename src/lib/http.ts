// Pluggable fetch. In the Tauri app we inject @tauri-apps/plugin-http's fetch,
// which runs requests from Rust and therefore isn't subject to browser CORS
// (many OpenAI-compatible providers don't send CORS headers). Tests use the
// global fetch.

type FetchFn = typeof globalThis.fetch;

let impl: FetchFn = (...args) => globalThis.fetch(...args);

export function setFetchImpl(f: FetchFn): void {
  impl = f;
}

export function httpFetch(input: string, init?: RequestInit): Promise<Response> {
  return impl(input, init);
}
