import { useState } from "react";
import type { Notice, NoticeList } from "../api/notices";
import { renderTokens, tokenizeInline } from "../runtime/inlineMarkdown";
import { cutToWords, noticeBlocks, noticeGist, noticeSections, splitLabel, type NoticeBlock } from "./noticeText";

type Props = {
  list: NoticeList | undefined;
  unavailable: boolean;
  onMarkRead: (id: string) => Promise<void>;
  onOpenTask: (taskId: string) => void;
  onRefresh: () => void;
};

const DAY_MS = 86_400_000;
/** A notice this long opens as its headings. */
const FOLD_ABOVE = 1_000;
/** A part this short is open from the start: folding it would cost a press. */
const SHORT_SECTION = 320;
const LIST_SHOWN = 3;

function sizeOf(blocks: NoticeBlock[]): number {
  return blocks.reduce((size, block) => size + (block.kind === "list" ? block.items.reduce((sum, item) => sum + item.text.length, 0) : block.text.length), 0);
}

function dayName(seconds: number, now: Date): string {
  const at = new Date(seconds * 1000);
  const midnight = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  // Rounded, because a day is 23 or 25 hours when the clocks change.
  const ago = Math.round((midnight(now) - midnight(at)) / DAY_MS);
  if (ago === 0) return "Today";
  if (ago === 1) return "Yesterday";
  return at.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
}

function clockTime(seconds: number): string {
  return new Date(seconds * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

/** The notices as the API ordered them, under what is not fixed and then each day. */
function groups(notices: Notice[], now: Date) {
  const grouped: { name: string; notices: Notice[] }[] = [];
  for (const notice of notices) {
    const name = notice.problem === "open" ? "Not fixed yet" : dayName(notice.posted_at, now);
    const last = grouped[grouped.length - 1];
    if (last?.name === name) last.notices.push(notice);
    else grouped.push({ name, notices: [notice] });
  }
  return grouped;
}

/** Text cut to a glance, with the rest one press away. */
function Folding({ text, most }: { text: string; most: number }) {
  const [whole, setWhole] = useState(false);
  const cut = whole ? text : cutToWords(text, most);
  return <>{renderTokens(tokenizeInline(cut), "t")}{cut !== text && <> <button type="button" className="linklike notice-more" onClick={() => setWhole(true)}>more</button></>}</>;
}

/** A list's first few items, with the rest one press away. */
function FoldingList({ block }: { block: Extract<NoticeBlock, { kind: "list" }> }) {
  const [whole, setWhole] = useState(false);
  // One item over is shown: the button would take its line.
  const shown = whole || block.items.length <= LIST_SHOWN + 1 ? block.items : block.items.slice(0, LIST_SHOWN);
  const List = block.ordered ? "ol" : "ul";
  return <>
    <List>{shown.map((item, at) => <li key={at} value={block.ordered ? item.value : undefined}><Folding text={item.text} most={110} /></li>)}</List>
    {shown.length < block.items.length && <button type="button" className="linklike notice-more" onClick={() => setWhole(true)}>Show {block.items.length - shown.length} more</button>}
  </>;
}

function NoticeBlocks({ blocks }: { blocks: NoticeBlock[] }) {
  return <>{blocks.map((block, index) => {
    const key = `b${index}`;
    if (block.kind === "heading") return <h5 key={key}>{block.text}</h5>;
    if (block.kind === "paragraph") {
      const { label, rest } = splitLabel(block.text);
      return <p key={key}>{label && <span className="notice-label">{label}</span>}<Folding text={rest} most={240} /></p>;
    }
    return <FoldingList key={key} block={block} />;
  })}</>;
}

/** A long notice opens as its headings, each opening its own part (ADR 0346). */
function NoticeText({ body }: { body: string }) {
  const { intro, sections } = noticeSections(noticeBlocks(body));
  if (body.length <= FOLD_ABOVE || sections.length < 2) return <div className="notice-body"><NoticeBlocks blocks={noticeBlocks(body)} /></div>;
  return <div className="notice-body">
    <NoticeBlocks blocks={intro} />
    {sections.map((section, index) => <details key={index} className="notice-section" open={sizeOf(section.blocks) <= SHORT_SECTION}>
      <summary><h5>{section.heading}</h5></summary>
      <div className="notice-section-text"><NoticeBlocks blocks={section.blocks} /></div>
    </details>)}
  </div>;
}

/**
 * Read-later notices (ADR 0209). Nothing here waits on the operator: what needs
 * them is in Needs you, so this page counts unread notices and never raises
 * them as pending work. A problem that is not over leads the list, which the
 * API orders (ADR 0345). Each is one line until it is opened, and opening it
 * marks it read, except a problem: reading one can end it, and it would move
 * down the page while being read (ADR 0346).
 */
export default function NoticesPage({ list, unavailable, onMarkRead, onOpenTask, onRefresh }: Props) {
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const [marking, setMarking] = useState<string>();
  const [failed, setFailed] = useState<string>();
  const markRead = async (id: string) => {
    setMarking(id);
    setFailed(undefined);
    try {
      await onMarkRead(id);
    } catch {
      setFailed(id);
    } finally {
      setMarking(undefined);
    }
  };
  const toggle = (notice: Notice) => {
    const opening = !opened.has(notice.id);
    setOpened(current => {
      const next = new Set(current);
      if (opening) next.add(notice.id);
      else next.delete(notice.id);
      return next;
    });
    if (opening && notice.read_at === null && notice.problem !== "open") void markRead(notice.id);
  };
  return <section className="queues notices" aria-label="Notices">
    <p className="muted parked-blurb">For reading when it suits you. Nothing waits on these; what needs you is in Needs you.</p>
    {unavailable && <p role="status">Notices are unavailable. Any shown are last known.</p>}
    {!unavailable && !list && <p role="status">Loading notices…</p>}
    {list?.notices.length === 0 && <p className="muted">No notices. Workers post here what they want you to read.</p>}
    {list && list.notices.length > 0 && <div className="notice-days">
      {groups(list.notices, new Date()).map(group => <section key={`${group.name}-${group.notices[0].id}`} className="notice-day" aria-label={group.name}>
        <h3>{group.name}</h3>
        <ul className="notice-list">
          {group.notices.map(notice => {
            const unread = notice.read_at === null;
            const open = opened.has(notice.id);
            const taskId = notice.task_id;
            return <li key={notice.id} data-unread={unread || undefined} data-problem={notice.problem ?? undefined}>
              <h4 className="notice-title">
                <button type="button" className="notice-toggle" aria-expanded={open} aria-controls={`notice-${notice.id}`} onClick={() => toggle(notice)}>
                  <span className="notice-name">{notice.title}</span>
                  <time dateTime={new Date(notice.posted_at * 1000).toISOString()} title={new Date(notice.posted_at * 1000).toLocaleString()}>
                    {notice.problem === "open" ? `${dayName(notice.posted_at, new Date())}, ${clockTime(notice.posted_at)}` : clockTime(notice.posted_at)}
                  </time>
                  <span className="notice-gist">
                    {notice.problem === "open" && <strong className="notice-problem">Problem, not fixed yet · </strong>}
                    {notice.problem === "over" && <span>Problem, now over · </span>}
                    {unread && <strong>Unread · </strong>}
                    {notice.posted_by_name ?? "A worker no longer on the roster"}
                    {!open && <> · {noticeGist(notice.body)}</>}
                  </span>
                </button>
              </h4>
              <div id={`notice-${notice.id}`} className="notice-open" hidden={!open}>
                {open && <>
                  {taskId && <p className="notice-meta">Task: <button type="button" className="linklike" onClick={() => onOpenTask(taskId)}>{notice.task_title ?? "Open its task"}</button></p>}
                  <NoticeText body={notice.body} />
                  {unread && (notice.problem === "open" || failed === notice.id) &&
                    <button type="button" className="secondary-button" disabled={marking === notice.id} onClick={() => void markRead(notice.id)}>Mark read</button>}
                  {failed === notice.id && <p role="alert">Could not mark this read. Try again.</p>}
                </>}
              </div>
            </li>;
          })}
        </ul>
      </section>)}
    </div>}
    {list && <small className="muted">{list.notices.length} shown of {list.retained_count} kept · up to {list.max_retained.toLocaleString()} for {list.retention_days} days.</small>}
    <div><button type="button" className="secondary-button" onClick={onRefresh}>Refresh notices</button></div>
  </section>;
}
