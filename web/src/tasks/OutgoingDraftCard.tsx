import { useState } from "react";

import type { OutgoingAction, OutgoingContent, OutgoingDraft, OutgoingMailbox, OutgoingPress } from "../api";
import BeeMascot from "../brand/BeeMascot";
import { JiraSeenBy, StaffOnlyChoice, useJiraAudience, type ReadAudience } from "./JiraAudience";

/** A press that went through, kept after its draft leaves Needs you. */
export type OutgoingResult = OutgoingPress & { id: string; content: OutgoingContent };

type PressHandler = (draft: OutgoingDraft, action: OutgoingAction, content: OutgoingContent, accountId: string | null) => void;

const isEmail = (content: OutgoingContent) => content.kind === "email" || content.kind === "email_reply";

function heading(draft: OutgoingDraft): string {
  const { content, thread } = draft;
  switch (content.kind) {
    case "email": return "Send an email";
    case "email_reply": return `Reply to ${thread?.sender_name || thread?.sender_address || "an email"}`;
    case "jira_comment": return `${content.staff_only ? "Staff-only note" : "Comment"} on ${content.issue_key}`;
    case "jira_issue": return `Create a ticket in ${content.project_key}`;
    case "switchboard_task": return `Ask ${content.to} to do this`;
    case "switchboard_message": return `Write to ${content.to}`;
  }
}

const isSwitchboard = (content: OutgoingContent) => content.kind === "switchboard_task" || content.kind === "switchboard_message";

function sendLabel(content: OutgoingContent): string {
  switch (content.kind) {
    case "jira_comment": return content.staff_only ? "Post staff-only note" : "Post comment";
    case "jira_issue": return "Create ticket";
    case "switchboard_task": return "Send task";
    case "switchboard_message": return "Send message";
    default: return "Send";
  }
}

function origin(content: OutgoingContent): string {
  if (isSwitchboard(content)) return "For the agent switchboard";
  return isEmail(content) ? "Email you asked for" : "Jira post you asked for";
}

function bodyLabel(content: OutgoingContent): string {
  switch (content.kind) {
    case "jira_issue": return "Description";
    case "jira_comment": return "Comment";
    case "switchboard_task": return "What to do";
    default: return "Message";
  }
}

/** One address per comma, semicolon, space or line, as people paste them. */
const addressList = (value: string) => value.split(/[\s,;]+/).filter(Boolean);

/**
 * An email or a Jira post the operator asked a worker for (ADR 0336), or a
 * task or message Queen would send a switchboard agent (ADR 0342).
 *
 * THE PRESS IS THE ONLY THING THAT SENDS. The card shows everyone it goes to
 * and every word, all of it editable, because the operator may have asked for
 * it in a terminal hours ago. Email and Jira go out under their name, and the
 * switchboard's as this Hive's agent.
 */
export default function OutgoingDraftCards({ drafts, mailboxes = [], results = [], busy = false, onReadAudience, onPress, onDrop, onReconnect, onDismissResult }: {
  drafts: OutgoingDraft[];
  mailboxes?: OutgoingMailbox[];
  results?: OutgoingResult[];
  busy?: boolean;
  onReadAudience?: ReadAudience;
  onPress?: PressHandler;
  onDrop?: (id: string) => void;
  onReconnect?: () => void;
  onDismissResult?: (id: string) => void;
}) {
  return (
    <>
      {drafts.map((draft) => (
        // A draft its worker rewrote starts again from the new words.
        <DraftCard key={`${draft.id}:${draft.drafted_at}`} draft={draft} mailboxes={mailboxes} busy={busy} onReadAudience={onReadAudience} onPress={onPress} onDrop={onDrop} onReconnect={onReconnect} />
      ))}
      {results.map((result) => <ResultCard key={result.id} result={result} onDismiss={onDismissResult} />)}
    </>
  );
}

function DraftCard({ draft, mailboxes, busy, onReadAudience, onPress, onDrop, onReconnect }: {
  draft: OutgoingDraft;
  mailboxes: OutgoingMailbox[];
  busy: boolean;
  onReadAudience?: ReadAudience;
  onPress?: PressHandler;
  onDrop?: (id: string) => void;
  onReconnect?: () => void;
}) {
  const [content, setContent] = useState(draft.content);
  const [to, setTo] = useState(draft.content.kind === "email" ? draft.content.to.join(", ") : "");
  const [cc, setCc] = useState(draft.content.kind === "email" ? draft.content.cc.join(", ") : "");
  const [chosen, setChosen] = useState<string | null>(null);
  const account = mailboxes.find((mailbox) => mailbox.id === chosen) ?? mailboxes[0];
  const drafted = draft.content.kind === "jira_issue" ? draft.content.assignee : undefined;
  const headingId = `outgoing-${draft.id}`;
  const locked = busy || draft.state === "sending";
  const email = isEmail(content);
  const final: OutgoingContent = content.kind === "email" ? { ...content, to: addressList(to), cc: addressList(cc) } : content;
  const audience = useJiraAudience(content.kind === "jira_comment" ? content.issue_key : null, onReadAudience);
  const missing = missingPart(final, account) ?? (content.kind === "jira_comment" && content.staff_only && audience === "project" ? "This project has no staff-only notes" : undefined);
  const press = (action: OutgoingAction) => onPress?.(draft, action, final, content.kind === "email" ? account?.id ?? null : null);
  const field = (label: string, value: string, change: (value: string) => void) => (
    <label className="outgoing-field">
      <span className="field-caption">{label}</span>
      <input type="text" value={value} disabled={locked} onChange={(event) => change(event.target.value)} />
    </label>
  );
  return (
    <section className="queen-attention-card outgoing-card" aria-labelledby={headingId}>
      <span className="queen-attention-bee" aria-hidden="true"><BeeMascot expression="focused" /></span>
      <div>
        <p className="eyebrow">{origin(content)}</p>
        <h3 id={headingId}>{heading(draft)}</h3>
        <p>
          {draft.worker_name ?? "A worker"} wrote this. Nothing goes out until you press.
          {draft.thread ? ` It answers ${draft.thread.sender_address}, about “${draft.thread.task_title}”.` : ""}
          {draft.for_task ? ` It is for “${draft.for_task}”, and the answer comes back there.` : ""}
        </p>
        {content.kind === "email" ? (
          <>
            {mailboxes.length > 1 ? (
              <label className="outgoing-field">
                <span className="field-caption">From</span>
                <select value={account?.id} disabled={locked} onChange={(event) => setChosen(event.target.value)}>
                  {mailboxes.map((mailbox) => <option key={mailbox.id} value={mailbox.id}>{mailbox.address}</option>)}
                </select>
              </label>
            ) : account ? <p className="muted">From {account.address}</p> : null}
            {field("To", to, setTo)}
            {field("Cc", cc, setCc)}
            {field("Subject", content.subject, (subject) => setContent({ ...content, subject }))}
          </>
        ) : null}
        {content.kind === "switchboard_task" || content.kind === "switchboard_message" ? field("To", content.to, (name) => setContent({ ...content, to: name })) : null}
        {content.kind === "jira_comment" ? field("Ticket", content.issue_key, (issue_key) => setContent({ ...content, issue_key })) : null}
        {content.kind === "jira_issue" ? (
          <>
            <div className="outgoing-pair">
              {field("Project", content.project_key, (project_key) => setContent({ ...content, project_key }))}
              {field("Type", content.issue_type, (issue_type) => setContent({ ...content, issue_type }))}
            </div>
            {drafted ? (
              <label className="outgoing-field">
                <span className="field-caption">Assigned to</span>
                <select
                  value={content.assignee ? "person" : "nobody"}
                  disabled={locked}
                  onChange={(event) => setContent({ ...content, assignee: event.target.value === "person" ? drafted : undefined })}
                >
                  <option value="person">{drafted.name}</option>
                  <option value="nobody">Nobody</option>
                </select>
              </label>
            ) : <p className="muted">Not assigned to anyone.</p>}
            {field("Title", content.summary, (summary) => setContent({ ...content, summary }))}
          </>
        ) : null}
        <label className="outgoing-field">
          <span className="field-caption">{bodyLabel(content)}</span>
          <textarea rows={7} value={content.body} disabled={locked} onChange={(event) => setContent({ ...content, body: event.target.value })} />
        </label>
        {content.kind === "jira_comment" ? (
          <>
            <StaffOnlyChoice audience={audience} checked={content.staff_only ?? false} disabled={locked} onChange={(staff_only) => setContent({ ...content, staff_only })} />
            <JiraSeenBy audience={audience} staffOnly={content.staff_only} />
          </>
        ) : null}
        <DraftStatus draft={draft} busy={busy} onReconnect={onReconnect} />
      </div>
      <div className="queen-attention-actions">
        <button className="primary-action" type="button" disabled={locked || !onPress || Boolean(missing)} title={missing} onClick={() => press("send")}>
          {draft.state === "uncertain" ? `${sendLabel(content)} again` : sendLabel(content)}
        </button>
        {email ? (
          <button className="secondary-button" type="button" disabled={locked || !onPress || Boolean(missing)} title={missing} onClick={() => press("save_draft")}>
            Save as Outlook draft
          </button>
        ) : null}
        <button className="secondary-button" type="button" disabled={locked || !onDrop} onClick={() => onDrop?.(draft.id)}>
          {email || isSwitchboard(content) ? "Don’t send" : "Don’t post"}
        </button>
      </div>
    </section>
  );
}

function missingPart(content: OutgoingContent, account: OutgoingMailbox | undefined): string | undefined {
  if (content.kind === "email") {
    if (!account) return "Connect a mailbox in Settings first";
    if (content.to.length === 0) return "Add an address first";
    if (!content.subject.trim()) return "Add a subject first";
  }
  if ((content.kind === "switchboard_task" || content.kind === "switchboard_message") && !content.to.trim()) return "Say who it goes to first";
  if (content.kind === "jira_comment" && !content.issue_key.trim()) return "Name the ticket first";
  if (content.kind === "jira_issue" && !(content.project_key.trim() && content.issue_type.trim() && content.summary.trim())) {
    return "Fill in the project, type and title first";
  }
  return content.body.trim() ? undefined : "Write the text first";
}

function DraftStatus({ draft, busy, onReconnect }: { draft: OutgoingDraft; busy: boolean; onReconnect?: () => void }) {
  if (draft.state === "sending") return <p className="muted" role="status">Sending…</p>;
  if (draft.state === "uncertain") {
    if (isSwitchboard(draft.content)) {
      return <p className="unanswered-email-failure" role="alert">{draft.error}. Pressing again with the same words cannot send it twice.</p>;
    }
    const where = isEmail(draft.content) ? "your Sent Items" : "Jira";
    return <p className="unanswered-email-failure" role="alert">{draft.error}. Check {where} before you press again, or it may go out twice.</p>;
  }
  if (draft.state !== "refused") return null;
  if (draft.error === "draft_permission_missing") {
    return (
      <p className="unanswered-email-failure" role="alert">
        <strong>Outlook has not let Swarm save drafts yet.</strong> Reconnect this mailbox once to allow it. Your edits are kept, and Send works as it is.{" "}
        {onReconnect ? <button className="text-button" type="button" disabled={busy} onClick={onReconnect}>Reconnect for drafts</button> : null}
      </p>
    );
  }
  return <p className="unanswered-email-failure" role="alert">Not sent. {(draft.error ?? "No reason was given").replace(/\.$/, "")}. Fix it and press again.</p>;
}

function ResultCard({ result, onDismiss }: { result: OutgoingResult; onDismiss?: (id: string) => void }) {
  const headingId = `outgoing-result-${result.id}`;
  const { content } = result;
  const said = result.state === "saved" ? "Saved in your Outlook drafts"
    : content.kind === "email" ? `Email sent to ${content.to.join(", ")}`
    : content.kind === "email_reply" ? "Reply sent"
    : content.kind === "jira_issue" ? `Created ${result.key ?? "the ticket"}`
    : content.kind === "jira_comment" ? `${content.staff_only ? "Staff-only note" : "Comment"} posted on ${result.key ?? content.issue_key}`
    : `${content.kind === "switchboard_task" ? "Task" : "Message"} sent to ${content.to}`;
  const place = isSwitchboard(content) ? "the switchboard" : isEmail(content) ? "Outlook" : "Jira";
  return (
    <section className="queen-attention-card outgoing-card" aria-labelledby={headingId}>
      <span className="queen-attention-bee" aria-hidden="true"><BeeMascot expression="focused" /></span>
      <div role="status">
        <p className="eyebrow">{isSwitchboard(content) ? "Agent switchboard" : isEmail(content) ? "Email" : "Jira"}</p>
        <h3 id={headingId}>{said}</h3>
        {result.state === "saved" ? <p>Swarm did not send it. Finish it in Outlook.</p> : null}
      </div>
      <div className="queen-attention-actions">
        {result.link ? <a className="text-button" href={result.link} target="_blank" rel="noreferrer">{isSwitchboard(content) ? "Open on" : "Open in"} {place}</a> : null}
        <button className="text-button" type="button" onClick={() => onDismiss?.(result.id)}>Dismiss</button>
      </div>
    </section>
  );
}
