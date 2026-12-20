import type { SharedWork } from "./workerWork";

/**
 * The work of a worker's repository that no worker holds, on a line of its
 * own: the summary above it is cut short in a narrow rail, and these numbers
 * must not be. It starts "Shared:" and uses the summary's own words, so
 * "ready" and "waiting" mean the same on both lines and only whose differs.
 *
 * A worker the operator keeps out of shared work (ADR 0330) is handed none of
 * those, so its line says that instead of counting work it will never get.
 */
export default function SharedWorkLine({ shared, keptOut = false }: { shared?: SharedWork; keptOut?: boolean }) {
  if (keptOut) {
    const pool = shared ? [shared.ready > 0 ? `${shared.ready} ready` : "", shared.waiting > 0 ? `${shared.waiting} waiting` : ""].filter(Boolean).join(" and ") : "";
    const others = pool ? ` The shared work of ${shared?.repository}, ${pool}, goes to its other workers.` : "";
    return (
      <span className="worker-shared-work kept-out" title={`You keep this worker out of shared work: Swarm hands it no shared task and no due check of its repository, and it runs only the work given to it.${others}`}>
        <span>Kept out of shared work</span>
      </span>
    );
  }
  if (!shared) return null;
  return (
    <span className="worker-shared-work">
      Shared:{" "}
      {shared.ready > 0 ? <span title={`Ready work every worker of ${shared.repository} shares. Swarm hands the best-placed task to the first of them to rest.`}>{shared.ready} ready</span> : null}
      {shared.ready > 0 && shared.waiting > 0 ? " · " : null}
      {shared.waiting > 0 ? <span className="waiting" title={`Work in ${shared.repository} that no worker holds and that cannot start yet: ${shared.waitingDetail}.`}>{shared.waiting} waiting</span> : null}
    </span>
  );
}
