import { useState } from "react";

/**
 * The operator says how a drafted reply should change, and Claude rewrites it
 * where they can read it before anything goes out.
 *
 * UNDO IS THE SAFETY: the expensive failure is a prompt that overshoots and
 * takes a good draft with it. It is offered only while the text is still the
 * revision, so it never throws away words typed since.
 */
export default function AskClaudeToChange({ body, busy, placeholder = "Halve it · warmer · drop the second paragraph", onRevise, onChange }: {
  body: string;
  busy?: boolean;
  placeholder?: string;
  /** Null when Claude could not do it, which leaves the text as it was. */
  onRevise: (instruction: string) => Promise<string | null>;
  onChange: (body: string) => void;
}) {
  const [instruction, setInstruction] = useState("");
  const [revision, setRevision] = useState<{ from: string; to: string } | null>(null);

  async function revise() {
    if (!instruction.trim()) return;
    const from = body;
    const to = await onRevise(instruction.trim());
    if (to === null) return;
    setRevision({ from, to });
    onChange(to);
    setInstruction("");
  }
  return (
    <div className="unanswered-email-revise">
      <label>
        <span className="field-caption">Ask Claude to change it</span>
        <input
          type="text"
          value={instruction}
          disabled={busy}
          placeholder={placeholder}
          onChange={(event) => setInstruction(event.target.value)}
          onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); void revise(); } }}
        />
      </label>
      <button className="secondary-button" type="button" disabled={busy || !instruction.trim()} onClick={() => void revise()}>Revise</button>
      {revision !== null && revision.to === body ? (
        <button className="text-button" type="button" disabled={busy} onClick={() => { onChange(revision.from); setRevision(null); }}>Undo revision</button>
      ) : null}
    </div>
  );
}

/** Length in words, which is how a reader judges "is this too long to send". */
export function countWords(body: string): number {
  const trimmed = body.trim();
  return trimmed === "" ? 0 : trimmed.split(/\s+/).length;
}
