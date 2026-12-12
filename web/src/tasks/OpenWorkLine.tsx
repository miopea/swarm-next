import { OPEN_PARTS, partLabel, type OpenPart } from "./openParts";

type Props = {
  /** Every open task on the board. */
  total: number;
  /** What the filters leave in each part, whichever part is chosen. */
  counts: Record<OpenPart, number>;
  /** The part the board is showing, or "all". */
  chosen: OpenPart | "all";
  onChoose: (part: OpenPart | "all") => void;
};

/**
 * How much work is open, and what it is. Choosing a part shows only its tasks;
 * choosing it again shows all of them.
 */
export default function OpenWorkLine({ total, counts, chosen, onChoose }: Props) {
  const matching = OPEN_PARTS.reduce((sum, part) => sum + counts[part.id], 0);
  if (total === 0) return null;
  return (
    <div className="open-work-line" role="group" aria-label="What the open work is">
      <strong>{matching === total ? `${total} open` : `${matching} of ${total} open`}</strong>
      {OPEN_PARTS.filter((part) => counts[part.id] || part.id === chosen).map((part) => (
        <button key={part.id} type="button" aria-pressed={chosen === part.id} title={part.help} onClick={() => onChoose(chosen === part.id ? "all" : part.id)}>
          <span>{counts[part.id]}</span> {partLabel(part, counts[part.id])}
        </button>
      ))}
    </div>
  );
}
