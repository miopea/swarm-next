import type { SharedWork } from "./workerWork";

/**
 * The work of a worker's repository that no worker holds, on a line of its
 * own: the summary above it is cut short in a narrow rail, and these numbers
 * must not be. It starts "Shared:" and uses the summary's own words, so
 * "ready" and "waiting" mean the same on both lines and only whose differs.
 */
export default function SharedWorkLine({ shared }: { shared?: SharedWork }) {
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
