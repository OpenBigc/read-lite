// Tolerant JSON parser for streaming LLM output. Given a prefix of an
// in-progress JSON object, it closes dangling strings/arrays/objects so the
// partial object can be rendered live. Returns null only when nothing
// meaningful can be recovered yet.

export function parsePartialJson<T = unknown>(input: string): T | null {
  const text = stripCodeFence(input).trim();
  if (!text) return null;

  // Fast path: already valid.
  try {
    return JSON.parse(text) as T;
  } catch {
    // fall through to repair
  }

  const repaired = repair(text);
  if (repaired === null) return null;
  try {
    return JSON.parse(repaired) as T;
  } catch {
    return null;
  }
}

function stripCodeFence(text: string): string {
  const t = text.trim();
  if (t.startsWith("```")) {
    // remove opening fence (optionally with language) and trailing fence
    return t
      .replace(/^```[a-zA-Z]*\s*/, "")
      .replace(/```\s*$/, "")
      .trim();
  }
  return text;
}

/**
 * Walk the characters, track the structural stack and string state, then
 * append whatever closers are needed to make the prefix parseable.
 */
function repair(text: string): string | null {
  const stack: string[] = []; // '{' or '['
  let inString = false;
  let escaped = false;
  let lastNonSpace = "";

  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (inString) {
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === '"') {
        inString = false;
      }
      continue;
    }

    if (ch === '"') {
      inString = true;
    } else if (ch === "{" || ch === "[") {
      stack.push(ch);
    } else if (ch === "}" || ch === "]") {
      stack.pop();
    }
    if (!/\s/.test(ch)) lastNonSpace = ch;
  }

  if (stack.length === 0 && !inString) {
    return text;
  }

  let out = text;

  // Close an open string first.
  if (inString) {
    // If we're mid-escape, drop the trailing backslash to avoid escaping the quote.
    if (escaped) out = out.slice(0, -1);
    out += '"';
    lastNonSpace = '"';
  }

  // Remove a dangling comma or a key with no value yet (e.g. `"foo":` or `,`).
  out = out.replace(/,\s*$/, "");
  // Trim a trailing `"key":` with no value.
  out = out.replace(/"[^"]*"\s*:\s*$/, "");
  out = out.replace(/,\s*$/, "");

  // Close remaining open structures in reverse order.
  for (let i = stack.length - 1; i >= 0; i--) {
    out += stack[i] === "{" ? "}" : "]";
  }

  void lastNonSpace;
  return out;
}
