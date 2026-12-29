/** Opens a card's ticket in the browser. Nothing when Swarm has no address for it. */
export default function JiraLink({ url, issueKey }: { url: string | undefined; issueKey: string }) {
  if (!url) return null;
  return <a className="text-button jira-link" href={url} target="_blank" rel="noreferrer" aria-label={`Open ${issueKey} in Jira`}>Open in Jira</a>;
}
