/**
 * The models costly enough to show beside a worker's name (ADR 0334). Opus is
 * this Hive's everyday model, and Sonnet and Haiku cost less, so the label
 * stays a warning rather than a column every worker fills.
 */
const COSTLY_FAMILIES = ["fable"];

/** Every family by name, for the one place that shows a single worker (ADR 0356). */
const FAMILIES = [...COSTLY_FAMILIES, "opus", "sonnet", "haiku"];

/**
 * "claude-fable-5-2" reads "Fable 5.2". A date or other long part after the
 * version is not part of the name. Any other model reads as nothing.
 */
export function costlyModelLabel(model?: string): string | undefined {
  return familyLabel(model, COSTLY_FAMILIES);
}

/** The same name for any Claude model: "Opus 5.6". */
export function modelLabel(model?: string): string | undefined {
  return familyLabel(model, FAMILIES);
}

function familyLabel(model: string | undefined, families: readonly string[]): string | undefined {
  const parts = (model ?? "").toLowerCase().split("-");
  const at = parts.findIndex((part) => families.includes(part));
  if (at < 0) return undefined;
  const version: string[] = [];
  for (const part of parts.slice(at + 1)) {
    if (!/^\d{1,2}$/.test(part)) break;
    version.push(part);
  }
  const family = parts[at].charAt(0).toUpperCase() + parts[at].slice(1);
  return version.length > 0 ? `${family} ${version.join(".")}` : family;
}

/**
 * The model a running worker's latest reply came from, in brackets after its
 * name, only when it is a costly one.
 */
export default function ModelTag({ model }: { model?: string }) {
  const label = costlyModelLabel(model);
  if (!label) return null;
  return (
    <span className="worker-model" title={`This worker's latest reply came from ${label}, which costs more than the everyday model. It changes when the worker next replies on another model.`}>
      ({label})
    </span>
  );
}
