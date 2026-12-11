// Port of Read Frog's selection classification: decide whether a selection
// should be treated as a dictionary term lookup or a sentence/paragraph
// translation. Mirrors the heuristics of isLookupTerm(): a short selection of
// one or a few words (or a small number of CJK characters) is a term; anything
// longer, or containing sentence punctuation, is a translation.

const SENTENCE_PUNCTUATION_RE = /[.!?;:，。！？；：…]/;
// Treat a selection spanning CJK scripts character-by-character.
const CJK_RE =
  /[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\uff66-\uff9f\uac00-\ud7af]/;

const MAX_LOOKUP_WORDS = 4;
const MAX_LOOKUP_CJK_CHARS = 8;

export type SelectionMode = "dictionary" | "translation";

function countCjkChars(text: string): number {
  let count = 0;
  for (const ch of text) {
    if (CJK_RE.test(ch)) count += 1;
  }
  return count;
}

function isMostlyCjk(text: string): boolean {
  const cjk = countCjkChars(text);
  const letters = (text.match(/[A-Za-z\u00c0-\u024f]/g) ?? []).length;
  return cjk > 0 && cjk >= letters;
}

/**
 * Decide if `text` should be looked up as a dictionary term (true) or
 * translated as a sentence/passage (false). Context-free, mirrors Read Frog.
 */
export function isLookupTerm(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return false;

  // A trailing period on a single token is likely an abbreviation (e.g. "etc."),
  // so ignore it; but a trailing period after multiple words marks a sentence.
  const isSingleToken = !/\s/.test(trimmed);
  const probe = isSingleToken ? trimmed.replace(/[.．]$/, "") : trimmed;
  if (SENTENCE_PUNCTUATION_RE.test(probe)) {
    return false;
  }

  if (isMostlyCjk(trimmed)) {
    // For CJK, no spaces delimit words; use character count.
    return countCjkChars(trimmed) <= MAX_LOOKUP_CJK_CHARS;
  }

  // Space-delimited scripts: count words.
  const words = trimmed.split(/\s+/).filter(Boolean);
  if (words.length > MAX_LOOKUP_WORDS) return false;

  // A single very long token is unlikely to be a dictionary word (e.g. a URL).
  if (words.length === 1 && words[0].length > 32) return false;

  return true;
}

export function classifySelection(text: string): SelectionMode {
  return isLookupTerm(text) ? "dictionary" : "translation";
}
