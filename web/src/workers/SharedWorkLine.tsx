import type { SharedWork } from "./workerWork";

/**
 * The work of a worker's repository that no worker holds, on a line of its
 * own: the summary above it is cut short in a narrow rail, and these numbers
 * must not be.
 */
export default function SharedWorkLine({ shared }: { shared?: SharedWork }) {
  if (!shared) return null;
  return (
    <span className="worker-shared-work">
      {shared.ready > 0 ? <span title={`Ready work every worker of ${shared.repository} shares. Swarm hands the best-placed task to the first of them to rest.`}>{shared.ready} shared ready</span> : null}
      {shared.ready > 0 && shared.waiting > 0 ? " · " : null}
      {shared.waiting > 0 ? <span className="waiting" title={`Other open work in ${shared.repository} that no worker holds: it waits for another task, a person or a date, or for Queen to give it to somebody.`}>{shared.waiting} waiting, no worker</span> : null}
    </span>
  );
}
