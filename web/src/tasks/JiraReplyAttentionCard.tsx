import { useState } from "react";

import type { JiraReplyAwaiting, JiraReplyPress, TaskState } from "../api";
import BeeMascot from "../brand/BeeMascot";
import AskClaudeToChange, { countWords } from "./AskClaudeToChange";
import { JiraSeenBy, StaffOnlyChoice, useJiraAudience, type ReadAudience } from "./JiraAudience";
import JiraLink from "./JiraLink";

/** A press Jira took, kept after the reply leaves Needs you. */
export type JiraReplyResult = JiraReplyPress & { task_id: string; issue_key: string; staff_only?: boolean };

/** A press still being carried out: the buttons wait for it. */
const IN_FLIGHT = new Set(["queued", "dispatching"]);

/** What Queen may post a reply as, in words (ADR 0258). */
const QUEEN_FACTS = { done: "the work is done", deployed: "it is deployed", needs_information: "information is missing" } as const;

/** Who can post this draft besides the operator: nobody, or Queen as a plain fact. */
function postedBy(item: JiraReplyAwaiting): string {
  if (item.posted || item.queen_may_post_as.length === 0) return "Nothing is posted until you press.";
  const facts = item.queen_may_post_as.map((kind) => QUEEN_FACTS[kind]).join(" or that ");
  return `Queen may post it as written if it only says that ${facts}. Otherwise it waits for you.`;
}

/** Where a task that carries the fix stands, in words. */
const OPEN_WORK_STATE: Partial<Record<TaskState, string>> = {
  draft: "not started", ready: "not started", active: "in progress", blocked: "waiting", review: "in review", awaiting_release: "waiting for its release",
  completed: "released, not in production yet",
};

/** Jira's refusal codes, in words the operator can act on. */
const JIRA_ERRORS: Record<string, string> = {
  permission_denied: "this Hive's Jira account is not allowed to comment on it",
  credentials_invalid: "Jira did not accept this Hive's credentials",
  not_configured: "Jira is not connected to this Hive",
  network_unavailable: "Jira could not be reached",
  invalid_response: "Jira answered in a way Swarm could not read",
  staff_notes_unavailable: "its project has no staff-only notes, so everyone who can open it would see this",
  response_limit_exceeded: "Jira's answer was too large to read",
};

function describeJiraError(code: string | null): string {
  if (!code) return "Jira did not say why";
  return JIRA_ERRORS[code] ?? code;
}

/**
 * Replies a worker drafted for a Jira ticket, for the operator to post
 * (ADR 0177). ONE CARD EACH, like the held resolutions it stands in for.
 *
 * THE PRESS POSTS. A worker used to ask the operator to approve a reply in a
 * decision and post it afterwards, and an approved reply sat off the ticket
 * for two minutes while that relay and the next Jira pass ran. The card shows
 * exactly what will be posted, lets the operator edit it, and one press sends
 * it before the card answers. Nothing else posts it, except Queen while the
 * operator lets her post one that only states a fact (ADR 0258); the card says
 * when she could.
 *
 * When the ticket's resolution also waits on the operator, the card offers
 * both in one press. The ticket resolves only once Jira has the reply.
 */
export default function JiraReplyAttentionCard({
  replies,
  issueUrls,
  results = [],
  busy = false,
  onReadAudience,
  onPost,
  onRevise,
  onDiscard,
  onDismissResult,
  onOpenTask,
}: {
  replies: JiraReplyAwaiting[];
  /** Each task's ticket in the browser. */
  issueUrls?: ReadonlyMap<string, string>;
  /** Presses Jira took, until the operator dismisses them. */
  results?: JiraReplyResult[];
  busy?: boolean;
  onReadAudience?: ReadAudience;
  onPost?: (item: JiraReplyAwaiting, body: string, resolve: boolean, staffOnly: boolean) => void;
  /** Rewrites the text as the operator says and returns it, saving and posting nothing. */
  onRevise?: (taskId: string, body: string, instruction: string) => Promise<string | null>;
  onDiscard?: (taskId: string) => void;
  onDismissResult?: (taskId: string) => void;
  onOpenTask: (taskId: string) => void;
}) {
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [staffChoices, setStaffChoices] = useState<Record<string, boolean>>({});
  const waiting = new Set(replies.map((item) => item.task_id));
  const finished = results.filter((result) => !waiting.has(result.task_id));
  if (replies.length === 0 && finished.length === 0) return null;
  return (
    <>
      {replies.map((item) => {
        const heading = `jira-reply-${item.task_id}`;
        // An edit belongs to the draft it was made on: a newer draft shows itself.
        const edit = `${item.task_id}:${item.drafted_at}`;
        const body = drafts[edit] ?? item.body;
        const write = (value: string) => setDrafts((current) => ({ ...current, [edit]: value }));
        // Kept from a press Jira did not take, so pressing again cannot make a
        // staff-only note into a reply.
        const staffOnly = staffChoices[edit] ?? item.posted?.staff_only ?? false;
        const inFlight = item.posted ? IN_FLIGHT.has(item.posted.state) : false;
        const disabled = busy || inFlight || !onPost;
        const empty = body.trim() === "";
        const author = item.worker_name ?? "The worker";
        const requester = item.requester_name ? `${item.requester_name}, who raised it` : "the person who raised it";
        const post = (resolve: boolean, primary: boolean) => (
          <button
            key={resolve ? "post-and-resolve" : "post"}
            className={primary ? "primary-action" : "secondary-button"}
            type="button"
            disabled={disabled || empty}
            title={empty ? "Write the reply first" : undefined}
            onClick={() => onPost?.(item, body, resolve, staffOnly)}
          >
            {staffOnly ? "Post staff-only note" : resolve ? "Post reply and resolve" : "Post reply"}
          </button>
        );
        return (
          <section key={item.task_id} className="queen-attention-card jira-reply-card" aria-labelledby={heading}>
            <span className="queen-attention-bee" aria-hidden="true"><BeeMascot expression="focused" /></span>
            <div>
              <p className="eyebrow">{item.project_name ? `${item.project_name} · Jira reply` : "Jira reply"}</p>
              <h3 id={heading}>Reply on {item.issue_key}</h3>
              <p>
                “{item.title}”. {author} drafted this reply to {requester}. {postedBy(item)}
              </p>
              <label className="jira-reply-body">
                <span className="field-caption">Draft reply for {item.issue_key}</span>
                <textarea
                  rows={5}
                  value={body}
                  disabled={busy || inFlight}
                  onChange={(event) => write(event.target.value)}
                />
              </label>
              <small className="muted">{countWords(body)} words</small>
              {inFlight ? null : <ReplySeenBy item={item} staffOnly={staffOnly} disabled={disabled} onStaffOnly={(value) => setStaffChoices((current) => ({ ...current, [edit]: value }))} onReadAudience={onReadAudience} />}
              {onRevise && !inFlight ? (
                <AskClaudeToChange
                  key={edit}
                  body={body}
                  busy={busy}
                  placeholder="Shorter · no technical detail · just say it is fixed"
                  onRevise={(instruction) => onRevise(item.task_id, body, instruction)}
                  onChange={write}
                />
              ) : null}
              {item.open_work.length > 0 ? (
                <div className="jira-open-work">
                  <p>
                    <strong>The fix is not live yet.</strong> {item.issue_key} stays open until {item.open_work.length === 1 ? "this task is" : "these tasks are"} live.
                    {" "}Swarm then writes a reply that says so, and you can resolve it.
                  </p>
                  <ul aria-label={`Work ${item.issue_key} waits for`}>
                    {item.open_work.map((piece) => (
                      <li key={piece.task_id}>
                        <button className="text-button" type="button" onClick={() => onOpenTask(piece.task_id)}>{piece.title}</button>
                        <span className="muted">{OPEN_WORK_STATE[piece.state] ?? piece.state.replaceAll("_", " ")}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              ) : item.resolution_held && staffOnly ? (
                <p className="muted">A staff-only note does not resolve the ticket. It then waits here for you to resolve.</p>
              ) : item.resolution_held ? (
                <p className="muted">
                  The ticket is complete here and waits for you to resolve it in Jira. Post reply and resolve
                  resolves it once Jira has the reply.
                </p>
              ) : item.resolution_waiting ? (
                <p className="muted">
                  The ticket is complete here. Jira resolves it once this reply is posted, or once you choose not
                  to post it.
                </p>
              ) : null}
              {item.posted ? <PostedStatus item={item} /> : null}
            </div>
            <div className="queen-attention-actions">
              {item.resolution_held && !staffOnly ? [post(true, true), post(false, false)] : post(false, true)}
              <button className="secondary-button" type="button" disabled={busy || inFlight || !onDiscard} onClick={() => onDiscard?.(item.task_id)}>
                Don&rsquo;t post
              </button>
              <button className="text-button" type="button" onClick={() => onOpenTask(item.task_id)}>
                Open the task
              </button>
              <JiraLink url={issueUrls?.get(item.task_id)} issueKey={item.issue_key} />
            </div>
          </section>
        );
      })}
      {finished.map((result) => {
        const heading = `jira-reply-result-${result.task_id}`;
        return (
          <section key={result.task_id} className="queen-attention-card jira-reply-card" aria-labelledby={heading}>
            <span className="queen-attention-bee" aria-hidden="true"><BeeMascot expression="focused" /></span>
            <div>
              <p className="eyebrow">Jira reply</p>
              <h3 id={heading}>{result.staff_only ? "Staff-only note" : "Reply"} posted on {result.issue_key}</h3>
              <p role="status">{result.staff_only ? "Jira has the note. The person who raised it was told nothing." : "Jira has the reply."}{resolutionSentence(result.resolution)}</p>
            </div>
            <div className="queen-attention-actions">
              <button className="text-button" type="button" onClick={() => onDismissResult?.(result.task_id)}>
                Dismiss
              </button>
              <button className="text-button" type="button" onClick={() => onOpenTask(result.task_id)}>
                Open the task
              </button>
              <JiraLink url={issueUrls?.get(result.task_id)} issueKey={result.issue_key} />
            </div>
          </section>
        );
      })}
    </>
  );
}

/** Who will read the draft, and the choice to keep it among staff (ADR 0361). */
function ReplySeenBy({ item, staffOnly, disabled, onStaffOnly, onReadAudience }: {
  item: JiraReplyAwaiting;
  staffOnly: boolean;
  disabled: boolean;
  onStaffOnly: (staffOnly: boolean) => void;
  onReadAudience?: ReadAudience;
}) {
  const audience = useJiraAudience(item.issue_key, onReadAudience);
  return (
    <>
      <StaffOnlyChoice audience={audience} checked={staffOnly} disabled={disabled} onChange={onStaffOnly} />
      <JiraSeenBy audience={audience} staffOnly={staffOnly} requester={item.requester_name ?? undefined} />
    </>
  );
}

function resolutionSentence(resolution: string | null): string {
  if (resolution === null) return "";
  if (resolution === "delivered") return " The ticket is resolved.";
  if (resolution === "queued" || resolution === "dispatching") return " Resolving it in Jira.";
  return " Jira did not resolve the ticket; the task says why.";
}

/** A press Jira has not taken yet: on its way, or why it did not go. */
function PostedStatus({ item }: { item: JiraReplyAwaiting }) {
  const posted = item.posted;
  if (!posted) return null;
  if (posted.error === "staff_note_not_confirmed") {
    return (
      <p className="unanswered-email-failure" role="alert">
        The note is on {item.issue_key}, but Jira did not say it kept it to staff. Check the ticket now: the person
        who raised it may see it. Then choose Don&rsquo;t post to clear this card.
      </p>
    );
  }
  if (posted.state === "conflict") {
    return (
      <p className="unanswered-email-failure" role="alert">
        Not posted: {describeJiraError(posted.error)}. Edit it and post again, or don&rsquo;t post it.
      </p>
    );
  }
  if (posted.state === "uncertain") {
    return (
      <p className="unanswered-email-failure" role="alert">
        Swarm stopped while posting this, so it may already be on the ticket. Check {item.issue_key} before you
        post it again.
      </p>
    );
  }
  if (posted.error) {
    return <p className="muted" role="status">Not posted yet: {describeJiraError(posted.error)}. Swarm tries again by itself.</p>;
  }
  return <p className="muted" role="status">Posting to Jira…</p>;
}
