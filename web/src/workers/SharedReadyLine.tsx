import type { SharedReady } from "./workerWork";

/**
 * The Ready work a worker shares with the others of its repository, on a line
 * of its own: the summary above it is cut short in a narrow rail, and this
 * number must not be.
 */
export default function SharedReadyLine({ shared }: { shared?: SharedReady }) {
  if (!shared) return null;
  return (
    <span className="worker-shared-ready" title={`Ready work every worker of ${shared.repository} shares. Swarm hands the best-placed task to the first of them to rest.`}>
      {shared.count} shared ready
    </span>
  );
}
