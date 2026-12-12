/**
 * Workers stopped at a permission dialog in their terminal (ADR 0206).
 *
 * A worker that reaches one does nothing until somebody answers it there, and
 * some dialogs cannot be allowed ahead of time. The roster said Awaiting you,
 * but nothing put the stop where the operator looks. One card per worker, as
 * Needs you counts them, read from the same record the server counts and
 * pushes, so the badge and the page agree. Laid out like the held-delivery
 * card, the other card about a terminal waiting on the operator. A dialog
 * Swarm will answer no says when, so the operator knows how long they have
 * (ADR 0275).
 */
export type PermissionPromptWorker = {
  id: string;
  name: string;
  permission_prompt: { tool: string | null; since: number; swarm_answers_no_at?: number };
};

function clock(seconds: number) {
  return new Date(seconds * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export default function PermissionPromptCard({
  workers,
  onOpenWorker,
}: {
  workers: PermissionPromptWorker[];
  onOpenWorker: (workerId: string) => void;
}) {
  return <>
    {workers.map((worker) => {
      const heading = `permission-prompt-${worker.id}`;
      const { tool, since, swarm_answers_no_at: noAt } = worker.permission_prompt;
      return (
        <section key={worker.id} className="queen-attention-card held-delivery-card permission-prompt-card" aria-labelledby={heading}>
          <div>
            <p className="eyebrow">Waiting for your permission</p>
            <h3 id={heading}>{worker.name} is stopped at a permission dialog</h3>
            <p>
              {tool ? `It asks to use ${tool}. ` : "Its engine did not name the tool. "}
              It does nothing until the dialog is answered in its terminal.
              {noAt ? ` If nobody answers by ${clock(noAt)}, Swarm answers no and ${worker.name} goes on without it.` : ""}
            </p>
            <p className="held-delivery-since">Since {new Date(since * 1000).toLocaleString()}</p>
          </div>
          <button type="button" onClick={() => onOpenWorker(worker.id)}>Open {worker.name}</button>
        </section>
      );
    })}
  </>;
}
