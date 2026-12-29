import { noteGist } from "../tasks/noteGist";

/**
 * A notice's plain text, read as the parts its writer typed.
 *
 * Workers write notices as text with dashes, numbers and short lines standing
 * alone as headings. Printed as typed, a long one is a wall nobody can scan
 * (ADR 0346). Only what is unmistakable becomes structure; anything else stays
 * a paragraph with its line breaks, so no words are ever lost to a guess.
 */
export type NoticeBlock =
  | { kind: "heading"; text: string }
  | { kind: "paragraph"; text: string }
  | { kind: "list"; ordered: boolean; items: { text: string; value: number }[] };

const BULLET = /^\s*[-•]\s+(.*)$/;
const NUMBERED = /^\s*(\d{1,3})\.\s+(.*)$/;
const MAX_HEADING = 80;

function headingOf(line: string, next: string | undefined): string | undefined {
  const marked = /^#{1,4}\s+(.+)$/.exec(line);
  if (marked) return marked[1];
  if (line.length > MAX_HEADING || BULLET.test(line) || NUMBERED.test(line)) return undefined;
  if (line.endsWith(":") && next !== undefined && (BULLET.test(next) || NUMBERED.test(next))) return line.slice(0, -1);
  return /\p{Lu}{3}/u.test(line) && !/\p{Ll}/u.test(line) && !/[.!?,;]$/.test(line) ? line : undefined;
}

export function noticeBlocks(body: string): NoticeBlock[] {
  const blocks: NoticeBlock[] = [];
  const lines = body.split(/\r?\n/);
  let open: NoticeBlock | undefined;
  lines.forEach((raw, index) => {
    const line = raw.trimEnd();
    if (!line.trim()) { open = undefined; return; }
    const heading = headingOf(line, lines[index + 1]);
    if (heading !== undefined) {
      blocks.push({ kind: "heading", text: heading });
      open = undefined;
      return;
    }
    const numbered = NUMBERED.exec(line);
    const text = numbered?.[2] ?? BULLET.exec(line)?.[1];
    if (text !== undefined) {
      const ordered = numbered !== null;
      if (open?.kind !== "list" || open.ordered !== ordered) {
        open = { kind: "list", ordered, items: [] };
        blocks.push(open);
      }
      open.items.push({ text, value: numbered ? Number(numbered[1]) : open.items.length + 1 });
      return;
    }
    // An indented line under a list item is the rest of that item.
    if (open?.kind === "list" && /^\s/.test(line)) {
      open.items[open.items.length - 1].text += ` ${line.trim()}`;
      return;
    }
    if (open?.kind === "paragraph") { open.text += `\n${line}`; return; }
    open = { kind: "paragraph", text: line };
    blocks.push(open);
  });
  return blocks;
}

/** The words Swarm puts before what a worker or Queen said of a breakage. */
const LABEL = /^((?:What broke|What was put back|Why it was not undone), in [^:\n]{1,40} words): /;

export function splitLabel(text: string): { label?: string; rest: string } {
  const match = LABEL.exec(text);
  return match ? { label: match[1], rest: text.slice(match[0].length) } : { rest: text };
}

/** One line for a closed notice: its sections when it has several, else its first sentence. */
export function noticeGist(body: string): string {
  const blocks = noticeBlocks(body);
  const headings = blocks.flatMap(block => block.kind === "heading" ? [block.text] : []);
  if (headings.length > 1 && blocks[0].kind === "heading") return headings.join(" · ");
  const first = blocks.find(block => block.kind !== "heading");
  if (!first) return headings.join(" · ");
  return noteGist(first.kind === "list" ? first.items[0].text : splitLabel(first.text).rest);
}
