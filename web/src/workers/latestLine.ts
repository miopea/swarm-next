/** A line that is only a label or a heading: "Steps:", "REPORT." */
const HEADING = /^(?:[\w ]{1,24}:|[A-Z ]{2,24}\.?)$/;

const ID = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{40}";
const REFERENCE = `(?:${ID}|https?://[^\\s),]+)`;
/** "(decision 01a2…)", "(https://…, head 3b0d…)", "(decision 01a2c9e8, resolved)". */
const ASIDE = new RegExp(`\\s*\\([^()]*(?:${REFERENCE}|\\b(?:decision|message|card|task) [0-9a-f]{8}\\b)[^()]*\\)`, "gi");
const HEAD = new RegExp(`,?\\s*\\bhead (?:${ID})`, "gi");
const BARE_ID = new RegExp(`\\s*\\b(?:${ID})\\b`, "gi");

/**
 * The same sentence without the numbers and links a worker cites for Swarm.
 * The header has two lines, and one decision number took most of one. The
 * whole note is still on its task, and in the line's own hover.
 */
function withoutReferences(line: string): string {
  const plain = line
    .replace(ASIDE, "")
    .replace(HEAD, "")
    .replace(BARE_ID, "")
    .replace(/https?:\/\/([^\s/),]+)[^\s),]*/g, "$1")
    .trim();
  // A note that was only a reference still says that much.
  return plain || line;
}

/**
 * What a worker's note says, in one line for the header.
 *
 * Workers write a wait as labelled lines for Swarm to read, "Waiting on:
 * operator" then "Needs: …". Shown as they are, the header would say "Waiting
 * on: operator" and stop before the part that matters.
 */
export function latestLine(note: string): string {
  const lines = note.split("\n").map((line) => line.trim()).filter(Boolean);
  const said = (label: string) => lines
    .find((line) => line.toLowerCase().startsWith(`${label}:`))
    ?.slice(label.length + 1).trim();
  const who = said("waiting on");
  if (who && lines[0].toLowerCase().startsWith("waiting on:")) {
    const needs = said("needs");
    const name = who.toLowerCase() === "operator" ? "you" : who;
    return withoutReferences(needs ? `Waiting on ${name}: ${needs}` : `Waiting on ${name}`);
  }
  return withoutReferences(lines.find((line) => !HEADING.test(line)) ?? lines[0] ?? "");
}

/** "just now", "6 min", "3 h", "2 d". */
export function shortAge(at: number, now = Date.now()): string {
  const minutes = Math.floor((Math.floor(now / 1000) - at) / 60);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours} h` : `${Math.floor(hours / 24)} d`;
}

/** Midnight where the operator is, in Unix seconds: what "today" counts from. */
export function startOfToday(now = new Date()): number {
  return Math.floor(new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000);
}
