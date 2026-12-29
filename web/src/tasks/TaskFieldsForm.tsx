import { useId, useState, type FormEvent } from "react";

import type { Task, TaskPriority, TaskUpdateInput } from "../api";
import TaskImportanceFields from "./TaskImportanceFields";
import { importanceChange, importanceOf, type ImportanceFields } from "./taskImportance";
import { OPERATOR_INSTRUCTION_LIMIT, TITLE_BYTE_LIMIT, clampTitleToBytes, titleByteLength, titleFits } from "./titleLimit";

type Fields = Required<Pick<TaskUpdateInput, "title" | "description" | "priority" | "operator_instruction">> & ImportanceFields;

function fieldsOf(task: Task): Fields {
  return { title: task.title, description: task.description, priority: task.priority, operator_instruction: task.operator_instruction ?? "", ...importanceOf(task) };
}

function sameFields(left: Fields, right: Fields): boolean {
  return left.title === right.title
    && left.description === right.description
    && left.priority === right.priority
    && left.operator_instruction === right.operator_instruction
    && left.due_on === right.due_on
    && left.impact === right.impact;
}

/**
 * A task's own fields, edited in place in its opened row (ADR 0239 amendment).
 *
 * Nothing is held until the operator types: the fields show the task as the
 * board last read it, so a refresh is seen at once. The first edit takes a
 * draft, and a refresh does not overwrite it. Save and Discard show only while
 * the draft differs from the task.
 */
export default function TaskFieldsForm({ task, busy, onSave }: {
  task: Task;
  busy: boolean;
  onSave: (input: TaskUpdateInput) => Promise<void>;
}) {
  const id = useId();
  const [draft, setDraft] = useState<Fields | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const saved = fieldsOf(task);
  const values = draft ?? saved;
  const dirty = draft !== null && !sameFields(draft, saved);
  const titleTooLong = values.title.trim().length > 0 && !titleFits(values.title);

  function edit<K extends keyof Fields>(field: K, value: Fields[K]) {
    setDraft({ ...values, [field]: value });
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!dirty || !values.title.trim() || titleTooLong) return;
    setSaveFailed(false);
    try {
      const { title, description, priority, operator_instruction } = values;
      await onSave({ title, description, priority, operator_instruction, ...importanceChange(task, values) });
      setDraft(null);
    } catch {
      setSaveFailed(true);
    }
  }

  return (
    <form className="task-fields-form" aria-label={`Edit ${task.title}`} onSubmit={(event) => void submit(event)}>
      <div className="task-fields-main">
        <label htmlFor={`${id}-title`}>Title</label>
        <input id={`${id}-title`} value={values.title} onChange={(event) => edit("title", event.target.value)} aria-invalid={titleTooLong || undefined} />
        {titleTooLong ? (
          <small className="task-title-limit" role="status">
            {titleByteLength(values.title.trim()) - TITLE_BYTE_LIMIT} too long. Punctuation copied from an email can count for more than one character.
            <button type="button" className="text-button" onClick={() => edit("title", clampTitleToBytes(values.title))}>Shorten it for me</button>
          </small>
        ) : null}
        <label htmlFor={`${id}-description`}>Work brief</label>
        <textarea id={`${id}-description`} value={values.description} onChange={(event) => edit("description", event.target.value)} maxLength={10000} rows={4} placeholder="Add the outcome, context, and what done looks like" />
      </div>
      <div className="task-fields-side">
        <label htmlFor={`${id}-instruction`}>How to approach this</label>
        <input
          id={`${id}-instruction`}
          value={values.operator_instruction}
          onChange={(event) => edit("operator_instruction", event.target.value)}
          maxLength={OPERATOR_INSTRUCTION_LIMIT}
          placeholder="Interview me first · Analyse this, do not act on it"
        />
        <label htmlFor={`${id}-priority`}>Priority</label>
        <select id={`${id}-priority`} value={values.priority} onChange={(event) => edit("priority", event.target.value as TaskPriority)}>
          <option value="low">Low</option><option value="normal">Normal</option><option value="high">High</option><option value="urgent">Urgent</option>
        </select>
        <TaskImportanceFields
          id={id}
          task={task}
          values={values}
          busy={busy}
          onChange={(importance) => setDraft((current) => ({ ...(current ?? saved), ...importance }))}
          onAnswer={onSave}
        />
      </div>
      {saveFailed && <p className="task-detail-save-error" role="alert">Changes were not saved. Your edits are still here—try again when the connection is ready.</p>}
      {dirty && (
        <div className="task-fields-actions">
          <button type="button" className="secondary-button" disabled={busy} onClick={() => { setDraft(null); setSaveFailed(false); }}>Discard</button>
          <button type="submit" disabled={busy || !values.title.trim() || titleTooLong}>{busy ? "Saving…" : "Save changes"}</button>
        </div>
      )}
    </form>
  );
}
