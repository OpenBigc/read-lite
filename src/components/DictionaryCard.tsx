// Renders a contextual dictionary entry: headword line (term, phonetic, POS,
// CEFR), contextual definition, the source sentence with the target term
// bolded, and its translation with the matching sense bolded, plus memory tips.

import type { DictionaryEntry, TermSpan } from "../lib/engine";

interface Props {
  entry: Partial<DictionaryEntry>;
  streaming: boolean;
}

// Bold the given spans inside `full`. Spans are matched in order, each starting
// the search after the previous match, so repeated words bold the right one.
function renderWithBold(full: string, spans: TermSpan[] | undefined) {
  if (!full) return null;
  const texts = (spans ?? [])
    .map((s) => s?.text)
    .filter((t): t is string => typeof t === "string" && t.length > 0);
  if (texts.length === 0) return <>{full}</>;

  const parts: Array<{ text: string; bold: boolean }> = [];
  let cursor = 0;
  for (const t of texts) {
    const idx = full.indexOf(t, cursor);
    if (idx === -1) continue;
    if (idx > cursor) parts.push({ text: full.slice(cursor, idx), bold: false });
    parts.push({ text: full.slice(idx, idx + t.length), bold: true });
    cursor = idx + t.length;
  }
  if (cursor < full.length) parts.push({ text: full.slice(cursor), bold: false });
  if (parts.length === 0) return <>{full}</>;

  return (
    <>
      {parts.map((p, i) =>
        p.bold ? <strong key={i}>{p.text}</strong> : <span key={i}>{p.text}</span>,
      )}
    </>
  );
}

export function DictionaryCard({ entry, streaming }: Props) {
  const hasHead = entry.term || entry.definition;
  if (!hasHead && streaming) {
    return <div className="rl-skeleton">查询中…</div>;
  }

  return (
    <div className="rl-dict">
      <div className="rl-dict-head">
        {entry.term && <span className="rl-term">{entry.term}</span>}
        {entry.phonetic && <span className="rl-phonetic">{entry.phonetic}</span>}
        {entry.partOfSpeech && <span className="rl-pos">{entry.partOfSpeech}</span>}
        {entry.difficulty && <span className="rl-cefr">{entry.difficulty}</span>}
      </div>

      {entry.definition && <div className="rl-definition">{entry.definition}</div>}

      {entry.sentence && (
        <div className="rl-context">
          <div className="rl-sentence">
            {renderWithBold(entry.sentence, entry.termInSentence)}
          </div>
          {entry.sentenceTranslation && (
            <div className="rl-sentence-trans">
              {renderWithBold(entry.sentenceTranslation, entry.termTranslation)}
            </div>
          )}
        </div>
      )}

      {entry.memoryTips && entry.memoryTips.length > 0 && (
        <ul className="rl-tips">
          {entry.memoryTips
            .filter((t) => typeof t === "string" && t.trim())
            .map((tip, i) => (
              <li key={i}>{tip}</li>
            ))}
        </ul>
      )}
    </div>
  );
}
