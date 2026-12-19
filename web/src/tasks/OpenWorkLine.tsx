import { OPEN_PARTS, partLabel, type OpenPart } from "./openParts";
import { checksCount } from "./taskChecks";

type Props = {
  /** Every open task on the board. */
  total: number;
  /** What the filters leave in each part, whichever part is chosen. */
  counts: Record<OpenPart, number>;
  /** The part the board is showing, or "all". */
  chosen: OpenPart | "all";
  onChoose: (part: OpenPart | "all") => void;
  /** Checks of finished work still to be read. None of them is in `total`. */
  checks: number;
  checksOpen: boolean;
  onToggleChecks: () => void;
};

/**
 * How much work is open, and what it is. Choosing a part shows only its tasks;
 * choosing it again shows all of them. The checks kept with finished work are
 * a number of their own after it (ADR 0324).
 */
export default function OpenWorkLine({ total, counts, chosen, onChoose, checks, checksOpen, onToggleChecks }: Props) {
  const matching = OPEN_PARTS.reduce((sum, part) => sum + counts[part.id], 0);
  if (total === 0 && checks === 0) return null;
  return (
    <div className="open-work-line" role="group" aria-label="What the open work is">
      <strong>{matching === total ? `${total} open` : `${matching} of ${total} open`}</strong>
      {OPEN_PARTS.filter((part) => counts[part.id] || part.id === chosen).map((part) => (
        <button key={part.id} type="button" aria-pressed={chosen === part.id} title={part.help} onClick={() => onChoose(chosen === part.id ? "all" : part.id)}>
          <span>{counts[part.id]}</span> {partLabel(part, counts[part.id])}
        </button>
      ))}
      {checks > 0 && (
        <button type="button" className="open-work-checks" aria-expanded={checksOpen} title="Not open work: short reads that show finished work did what it was for" onClick={onToggleChecks}>
          <span>{checks}</span> {checksCount(checks).split(" ")[1]} kept with finished work
        </button>
      )}
    </div>
  );
}
