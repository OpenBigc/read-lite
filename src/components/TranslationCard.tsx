// Renders a streamed plain-text translation of a sentence or passage.

interface Props {
  source: string;
  text: string;
  streaming: boolean;
}

export function TranslationCard({ source, text, streaming }: Props) {
  return (
    <div className="rl-translate">
      {source && <div className="rl-source">{source}</div>}
      <div className="rl-trans-body">
        {text ? text : streaming ? <span className="rl-skeleton">翻译中…</span> : null}
        {streaming && text && <span className="rl-caret">▍</span>}
      </div>
    </div>
  );
}
