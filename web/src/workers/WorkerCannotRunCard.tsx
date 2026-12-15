import type { Worker } from "../api";

type CannotRun = Pick<Worker, "id" | "name" | "runtime_error" | "idle_workspace_fault">;

type Props = {
  workers: CannotRun[];
  onOpen: (workerId: string) => void;
};

/**
 * The workers this card lists, and so the ones Needs you counts.
 *
 * A worker whose only fault is a missing or unwritable workspace, and that
 * nothing needs to run, is left out: two workers the operator stood down on
 * purpose had their checkouts removed, and this card then held them with
 * nothing to clear it but opening them. The roster still marks them Blocked.
 */
export function workersThatCannotRun<T extends CannotRun>(workers: T[]): T[] {
  return workers.filter((worker) => worker.runtime_error && !worker.idle_workspace_fault);
}

/**
 * Workers that cannot run, and why, where the operator will actually see it.
 *
 * ⚠️ THE GAP THIS CLOSES COST TEN MINUTES OF A DEAD QUEEN. When a worker's
 * automatic recovery gives up it records a runtime error, which renders as a
 * Blocked chip on the roster and a WARN in the journal — and nothing else. The
 * operator found out by noticing the chip and asking what it meant. At three in
 * the morning nobody is looking at the roster, and when the worker in question
 * is Queen the entire coordination layer is stopped: no routing, no review, no
 * dispatch, silently.
 *
 * ONE CARD HOWEVER MANY WORKERS, like the held-delivery and return-recovery
 * cards beside it. The count on the badge has to agree with the page, because a
 * badge that disagrees teaches the operator to stop believing the badge.
 */
export default function WorkerCannotRunCard({ workers, onOpen }: Props) {
  const stopped = workersThatCannotRun(workers);
  if (stopped.length === 0) return null;
  return <section className="queen-attention-card held-delivery-card" aria-label="A worker cannot run">
    <div>
      <p className="eyebrow">Stopped</p>
      <h3>{stopped.length === 1 ? "A worker cannot run" : `${stopped.length} workers cannot run`}</h3>
      <ul>{stopped.map((worker) => <li key={worker.id}>
        <strong>{worker.name}</strong>{": "}{worker.runtime_error}
      </li>)}</ul>
      {/* Said plainly, because the difference between "it will come back" and
          "it will not" is the whole reason this card exists. */}
      <p>Automatic restarts have stopped for these workers. They stay down until you start them.</p>
    </div>
    <button type="button" onClick={() => stopped[0] && onOpen(stopped[0].id)}>Open worker</button>
  </section>;
}
