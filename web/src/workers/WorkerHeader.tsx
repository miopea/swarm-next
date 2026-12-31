import type { DecisionRequest, RepositoryState, Task, Worker, WorkerLatest } from "../api";
import { waitLine } from "../tasks/taskWait";
import { latestLine, shortAge } from "./latestLine";
import { costlyModelLabel, modelLabel } from "./ModelTag";
import { workerSilence, workerSwitcherLine } from "./workerAttention";
import { repositoryName } from "./workerRoster";
import type { WorkerWork } from "./workerWork";

export interface WorkerHeaderProps {
  worker: Worker;
  work?: WorkerWork;
  /** What it is busy with when no task is Active, such as reading a check. */
  busyWith?: string;
  /** Its oldest question that waits on the operator. */
  question?: DecisionRequest;
  latest?: WorkerLatest;
  /** Absent while unread, `null` when the workspace is not a Git checkout. */
  repository?: RepositoryState | null;
  /** Its terminal's connection, said only while it is not connected. */
  connection?: string;
  nightWatch?: boolean;
  engagement?: { deviceClass: "desktop" | "mobile"; detail: string };
  onClaim: () => void;
  onOpenQueue: (workerId: string, focusTaskId?: string) => void;
  onOpenUnreleased: (workerId: string) => void;
  onAnswer: (decisionId: string) => void;
}

/** What the middle section calls the task it shows. Only Active work is being worked on. */
const CURRENT_LABEL: Partial<Record<Task["state"], string>> = {
  active: "Working on",
  ready: "Next up",
  review: "In review",
  blocked: "Waiting",
  awaiting_release: "Not live yet",
  draft: "Draft",
};

/**
 * The desktop header above a worker's terminal: who it is, what it is on, and
 * what last happened (ADR 0356). A phone has its switcher instead.
 *
 * What is normal is not said. A lost connection, Night Watch and another
 * device holding the worker each show only while they are true.
 */
export default function WorkerHeader({
  worker, work, busyWith, question, latest, repository, connection, nightWatch, engagement, onClaim, onOpenQueue, onOpenUnreleased, onAnswer,
}: WorkerHeaderProps) {
  const line = workerSwitcherLine(worker);
  const silence = workerSilence(worker);
  const model = modelLabel(worker.reply_model);
  const current = work?.current;
  // Busy with something the board holds no Active task for: that is what it is
  // working on, and its next task is not.
  const busy = current?.state === "active" ? undefined : busyWith;
  const next = busy || current?.state !== "active" ? undefined : work?.next;
  const wait = !busy && current ? waitLine(current) : null;
  const others = (work?.openCount ?? 0) - (busy ? 0 : 1) - (next ? 1 : 0);
  return (
    <div className="worker-header">
      <section aria-label="Worker">
        <div className="worker-header-name">
          <h2 title={worker.name}>{worker.name}</h2>
          {model ? <span className={`worker-header-model${costlyModelLabel(worker.reply_model) ? " costly" : ""}`} title="The model this worker's latest reply came from.">{model}</span> : null}
        </div>
        <div className="worker-header-line">
          {connection && connection !== "connected"
            ? <span className="worker-header-alert" role="status">Terminal {connection.replace("_", " ")}</span>
            : <span className={`worker-header-state worker-state-${line.key}`}>{line.state}{silence ? <small title="How long its terminal has been quiet">{silence}</small> : null}</span>}
          {nightWatch ? <span className="worker-header-night">Night Watch</span> : null}
        </div>
        {/* It takes the branch's line: side by side with a lost connection,
            the second warning was cut in half. */}
        {worker.unconfirmed_delivery ? (
          <div className="worker-header-line"><span className="worker-header-alert" role="status" title="Swarm wrote a briefing to this worker and could not confirm it landed. Check the terminal below.">Briefing unconfirmed</span></div>
        ) : repository?.branch || repository?.detached ? (
          <div className="worker-header-line worker-header-repository" title={`${repositoryName(worker.workspace)}, ${repository.detached ? "detached HEAD" : repository.branch}`}>
            <code>{repository.detached ? "detached" : repository.branch}</code>
            {repository.changed_paths ? <span>{repository.changed_paths} {repository.changed_paths === 1 ? "file" : "files"}</span> : null}
          </div>
        ) : null}
      </section>
      <section aria-label="Work">
        <p className="worker-header-label">
          {busy || !current ? "Working on" : CURRENT_LABEL[current.state] ?? "Working on"}
          {current?.state === "active" && latest?.active_since ? ` · ${shortAge(latest.active_since)}` : ""}
        </p>
        {busy ? <p className="worker-header-text">{busy}</p>
          : current ? <button type="button" className="worker-header-text" title={current.title} onClick={() => onOpenQueue(worker.id, current.id)}>{current.title}</button>
            : <p className="worker-header-text quiet">Nothing assigned</p>}
        <div className="worker-header-line">
          {next ? <><span>Next</span><button type="button" className="worker-header-next" title={next.title} onClick={() => onOpenQueue(worker.id, next.id)}>{next.title}</button></>
            : wait ? <span className="worker-header-next" title={wait}>{wait}</span> : null}
          {others > 0 ? <button type="button" className="worker-header-link" aria-label={`Show all ${work?.openCount} open tasks for ${worker.name}`} title={work?.summary} onClick={() => onOpenQueue(worker.id)}>+{others}</button> : null}
        </div>
      </section>
      <section aria-label="Latest">
        {engagement ? (
          <>
            <p className="worker-header-label">Open elsewhere</p>
            <p className="worker-header-text" role="status" title={engagement.detail}>{engagement.deviceClass === "mobile" ? "Your phone has this worker" : "Another desktop has this worker"}</p>
            <div className="worker-header-line"><button type="button" className="worker-header-action" title="Show this worker here. It is not sent anything, and the other screen keeps running." onClick={onClaim}>Work here</button></div>
          </>
        ) : question ? (
          <>
            <p className="worker-header-label">Asks you</p>
            <p className="worker-header-text asked" title={question.title}>{question.title}</p>
            <div className="worker-header-line"><button type="button" className="worker-header-action" onClick={() => onAnswer(question.id)}>Answer</button></div>
          </>
        ) : (
          <>
            <p className="worker-header-label">Latest{latest?.update ? ` · ${shortAge(latest.update.at)}${shortAge(latest.update.at) === "just now" ? "" : " ago"}` : ""}</p>
            {latest?.update ? <p className="worker-header-text" title={`${latest.update.task_title}\n\n${latest.update.note}`}>{latestLine(latest.update.note)}</p>
              : <p className="worker-header-text quiet">{latest ? "No recent update" : ""}</p>}
            <div className="worker-header-line">
              {latest?.finished ? <span className="worker-header-finished">{latest.finished} finished today</span> : null}
              {work?.waiting ? <button type="button" className="worker-header-link" onClick={() => onOpenQueue(worker.id)}>{work.waiting} waiting</button> : null}
              {work?.unreleased ? <button type="button" className="worker-header-link" onClick={() => onOpenUnreleased(worker.id)}>{work.unreleased} not live yet</button> : null}
            </div>
          </>
        )}
      </section>
    </div>
  );
}
