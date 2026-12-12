/**
 * One scannable line out of a worker's handoff note.
 *
 * ⚠️ THESE NOTES ARE NOT WRITTEN FOR THIS SCREEN. They are worker-to-Queen
 * handoffs — markdown, capitals, several hundred words — and rendering one
 * whole made this list a wall of text the operator could not scan, which is
 * the opposite of what a Parked tab is for. The first sentence is a summary;
 * the rest belongs on the task, one click away.
 */
export function noteGist(note: string | null | undefined) {
  if (!note) return "";
  const flattened = note
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/[*_`#>|]+/g, "")
    .replace(/\s+/g, " ")
    .trim();
  if (!flattened) return "";
  const stop = flattened.search(/[.!?](\s|$)/);
  const sentence = stop > 0 ? flattened.slice(0, stop + 1) : flattened;
  return sentence.length > 150 ? `${sentence.slice(0, 149).trimEnd()}…` : sentence;
}
