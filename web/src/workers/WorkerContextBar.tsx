import type { Worker } from "../api";

export interface WorkerContextBarProps {
  worker: Worker;
  /** Set only when a device other than this one is driving the worker. */
  engagement?: { deviceClass: "desktop" | "mobile"; detail: string };
  /** Takes the worker back for this screen, without sending it anything. */
  onClaim: () => void;
}

/**
 * What a phone shows beside its worker switcher: only what needs the
 * operator, because the row is the name and Work here on their ruling. A
 * desktop has WorkerHeader instead (ADR 0356).
 */
export default function WorkerContextBar({ worker, engagement, onClaim }: WorkerContextBarProps) {
  return (
    <div className="worker-context" aria-label={`Work owned by ${worker.name}`}>
      {worker.unconfirmed_delivery ? (
        <span
          className="worker-unconfirmed-detail"
          role="status"
          title="Swarm wrote a briefing to this worker and could not confirm the worker received it. Nothing is retried automatically, because a briefing delivered twice is worse than one the operator was told about."
        >
          <span className="worker-unconfirmed-mark" aria-hidden="true">!</span>
          <span className="worker-unconfirmed-text">Briefing unconfirmed — check the terminal below</span>
        </span>
      ) : null}
      {/* Naming the device that holds it and offering nothing to do about it
          left one remedy: type into the worker, which sends real input to a
          real provider. Reclaiming a screen is not instructing an agent. */}
      {engagement ? (
        <button
          type="button"
          className="worker-claim"
          title="Show this worker here. It is not sent anything, and the other screen keeps running."
          onClick={onClaim}
        >Work here</button>
      ) : null}
    </div>
  );
}
