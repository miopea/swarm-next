import { useState } from "react";

import type { Task, TaskImpact, TaskUpdateInput } from "../api";
import { answeredProposal, dueDay, impactLabels, type ImportanceFields } from "./taskImportance";

/**
 * When a task is due and who it affects, with what somebody proposed and
 * nobody has confirmed (ADR 0263). A proposal decides nothing until it is
 * used here or confirmed by Queen.
 */
export default function TaskImportanceFields({ id, task, values, busy, onChange, onAnswer }: {
  id: string;
  task: Task;
  values: ImportanceFields;
  busy: boolean;
  onChange: (values: ImportanceFields) => void;
  /** Saves the answer to a proposal at once, apart from the form's other edits. */
  onAnswer: (input: TaskUpdateInput) => Promise<void>;
}) {
  const [failed, setFailed] = useState(false);
  const proposed = task.importance?.proposed;

  async function answer(use: boolean) {
    const input = answeredProposal(task, use);
    setFailed(false);
    try {
      await onAnswer(input);
      onChange({
        due_on: input.due_on === undefined ? values.due_on : input.due_on ?? "",
        impact: input.impact === undefined ? values.impact : input.impact ?? "",
      });
    } catch {
      setFailed(true);
    }
  }

  return (
    <>
      <label htmlFor={`${id}-due`}>Due date</label>
      <input id={`${id}-due`} type="date" value={values.due_on} onChange={(event) => onChange({ ...values, due_on: event.target.value })} />
      <label htmlFor={`${id}-impact`}>Who it affects</label>
      <select id={`${id}-impact`} value={values.impact} onChange={(event) => onChange({ ...values, impact: event.target.value as TaskImpact | "" })}>
        <option value="">Not set</option>
        {Object.entries(impactLabels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
      </select>
      {proposed && (
        <div className="task-proposal" role="group" aria-label="Proposed due date or impact">
          <p>
            <strong>{proposed.by ?? "You"} proposed: {[proposed.due_on ? `due ${dueDay(proposed.due_on)}` : null, proposed.impact ? impactLabels[proposed.impact].toLowerCase() : null].filter(Boolean).join(", ")}.</strong>{" "}
            <span>{proposed.reason}</span>
          </p>
          <button type="button" className="secondary-button" disabled={busy} onClick={() => void answer(true)}>Use it</button>
          <button type="button" className="text-button" disabled={busy} onClick={() => void answer(false)}>Turn it down</button>
          {failed && <small role="alert">That was not saved. Try again when the connection is ready.</small>}
        </div>
      )}
    </>
  );
}
