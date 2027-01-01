import { useEffect, useRef, useState } from "react";

import type { JiraAudience } from "../api";

/** Reads who sees an ordinary comment on a ticket (ADR 0361). */
export type ReadAudience = (issueKey: string) => Promise<JiraAudience>;

/** What is known so far: still asking, or Jira could not say. */
export type KnownAudience = JiraAudience | "checking" | "unknown";

const ISSUE_KEY = /^[a-z][a-z0-9_]*-\d+$/i;

/** Who sees a comment on this ticket, asked again when the ticket changes. */
export function useJiraAudience(issueKey: string | null, read?: ReadAudience): KnownAudience {
  const key = issueKey?.trim().toUpperCase() ?? "";
  const askable = Boolean(read) && ISSUE_KEY.test(key);
  const [answer, setAnswer] = useState<{ key: string; audience: KnownAudience } | null>(null);
  const reader = useRef(read);
  useEffect(() => { reader.current = read; });
  useEffect(() => {
    if (!askable) return;
    let current = true;
    reader.current?.(key).then(
      (audience) => { if (current) setAnswer({ key, audience }); },
      () => { if (current) setAnswer({ key, audience: "unknown" }); },
    );
    return () => { current = false; };
  }, [askable, key]);
  if (!askable) return "unknown";
  return answer?.key === key ? answer.audience : "checking";
}

/** Says who will see the words on the ticket, before they are posted. */
export function JiraSeenBy({ audience, staffOnly = false, requester = "The person who raised it" }: {
  audience: KnownAudience;
  staffOnly?: boolean;
  requester?: string;
}) {
  return (
    <p className={`jira-seen-by${staffOnly && audience !== "project" ? " staff-only" : ""}`}>
      <strong>Who sees it:</strong> {seenBy(audience, staffOnly, requester)}
    </p>
  );
}

function seenBy(audience: KnownAudience, staffOnly: boolean, requester: string): string {
  if (staffOnly && audience === "project") return "this project has no staff-only notes, so this cannot be posted as one.";
  if (staffOnly) return "only people who work the ticket in Jira. The person who raised it does not.";
  if (audience === "checking") return "checking…";
  if (audience === "requester") return `${requester} does, and so does everyone who works the ticket.`;
  if (audience === "project") return "everyone who can open the ticket in Jira.";
  return "Swarm could not check. Assume the person who raised it does.";
}

/** Offered only where Jira keeps such notes, or to take the choice back. */
export function StaffOnlyChoice({ audience, checked, disabled, onChange }: {
  audience: KnownAudience;
  checked: boolean;
  disabled: boolean;
  onChange: (staffOnly: boolean) => void;
}) {
  if (audience !== "requester" && !checked) return null;
  return (
    <label className="jira-staff-only">
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
      <span>Staff-only note</span>
    </label>
  );
}
