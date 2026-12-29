import { useState } from "react";
import type { NoticeList } from "../api/notices";

type Props = {
  list: NoticeList | undefined;
  unavailable: boolean;
  onMarkRead: (id: string) => Promise<void>;
  onOpenTask: (taskId: string) => void;
  onRefresh: () => void;
};

function when(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString();
}

/**
 * Read-later notices (ADR 0209). Nothing here waits on the operator: what needs
 * them is in Needs you, so this page counts unread notices and never raises
 * them as pending work. A problem that is not over leads the list, which the
 * API orders (ADR 0345).
 */
export default function NoticesPage({ list, unavailable, onMarkRead, onOpenTask, onRefresh }: Props) {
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
  return <section className="queues notices" aria-label="Notices">
    <p className="muted parked-blurb">Notices are for reading when it suits you. Nothing waits on them; what needs you is in Needs you.</p>
    {unavailable && <p role="status">Notices are unavailable. Any shown are last known.</p>}
    {!unavailable && !list && <p role="status">Loading notices…</p>}
    {list?.notices.length === 0 && <p className="muted">No notices. Workers post here what they want you to read.</p>}
    {list && list.notices.length > 0 && <ul className="parked-list notice-list">
      {list.notices.map(notice => {
        const unread = notice.read_at === null;
        const taskId = notice.task_id;
        return <li key={notice.id} data-unread={unread || undefined} data-problem={notice.problem ?? undefined}>
          <article aria-labelledby={`notice-${notice.id}`}>
            <div className="parked-row">
              <h3 id={`notice-${notice.id}`} className="parked-title notice-title">{notice.title}</h3>
              {unread
                ? <button type="button" className="secondary-button parked-open" disabled={marking === notice.id} onClick={() => void markRead(notice.id)}>Mark read</button>
                : <span className="muted notice-read">Read {when(notice.read_at ?? notice.posted_at)}</span>}
            </div>
            <p className="muted parked-meta">
              {notice.problem === "open" && <strong className="notice-problem">Problem, not fixed yet · </strong>}
              {notice.problem === "over" && <span>Problem, now over · </span>}
              {unread && <strong className="notice-unread">Unread · </strong>}
              {notice.posted_by_name ?? "A worker no longer on the roster"} · <time dateTime={new Date(notice.posted_at * 1000).toISOString()}>{when(notice.posted_at)}</time>
              {taskId && <> · <button type="button" className="linklike" onClick={() => onOpenTask(taskId)}>{notice.task_title ?? "Open its task"}</button></>}
            </p>
            <p className="notice-body">{notice.body}</p>
            {failed === notice.id && <p role="alert">Could not mark this read. Try again.</p>}
          </article>
        </li>;
      })}
    </ul>}
    {list && <small className="muted">{list.notices.length} shown of {list.retained_count} kept · up to {list.max_retained.toLocaleString()} for {list.retention_days} days.</small>}
    <div><button type="button" className="secondary-button" onClick={onRefresh}>Refresh notices</button></div>
  </section>;
}
