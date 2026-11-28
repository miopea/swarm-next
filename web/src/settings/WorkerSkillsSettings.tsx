import { useCallback, useState } from "react";
import { fetchWorkerSkills, setWorkerSkill, type WorkerSkill } from "../api";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

/**
 * Swarm's own skills, which it gives every Claude session it starts (ADR 0191),
 * and one switch each to turn a skill off for the whole Hive.
 *
 * Each is on unless the operator turns it off, so a skill a later release adds
 * reaches the sessions it serves without anyone choosing it. The operator, on
 * moving them out of the shared Claude configuration: "it cleans it up out of
 * the claude config which becomes more about claude code cli in general not
 * swarm specific".
 */
export default function WorkerSkillsSettings({ operatorToken }: { operatorToken: string }) {
  const [skills, setSkills] = useState<WorkerSkill[]>();
  const [saving, setSaving] = useState<string>();
  const [error, setError] = useState<string>();
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      setSkills((await fetchWorkerSkills(operatorToken, signal)).skills);
    } catch {
      if (!signal.aborted) setError("Could not load Swarm's skills. It will retry.");
    }
  }, [operatorToken]);
  useVisiblePolling(load, true, null);

  async function choose(name: string, enabled: boolean) {
    setSaving(name);
    setError(undefined);
    try {
      setSkills((await setWorkerSkill(operatorToken, name, enabled)).skills);
    } catch {
      setError(`/${name} was not saved. Try again.`);
    } finally {
      setSaving(undefined);
    }
  }

  return (
    <section id="settings-worker-skills" className="settings-card worker-skills-settings" aria-labelledby="worker-skills-heading">
      <div><p className="eyebrow">Workers</p><h3 id="worker-skills-heading">Swarm skills</h3></div>
      <small className="worker-skills-detail">Swarm gives these to every Claude session it starts. Type the name, such as /task, or ask for it in your own words.</small>
      {skills?.map((skill) => (
        <label key={skill.name} className="worker-autostart">
          <input
            type="checkbox"
            checked={skill.enabled}
            disabled={saving !== undefined}
            onChange={(event) => void choose(skill.name, event.target.checked)}
          />
          <span><strong>/{skill.name}</strong><small>{skill.summary} {servedBy(skill.roles)}</small></span>
        </label>
      ))}
      <small className="worker-skills-detail">A change reaches each worker the next time it starts. Until then, the left panel lists the workers still on the old setting and can restart them.</small>
      {error && <p role="alert">{error}</p>}
    </section>
  );
}

function servedBy(roles: WorkerSkill["roles"]): string {
  if (roles.includes("queen") && roles.includes("worker")) return "For Queen and workers.";
  return roles.includes("queen") ? "For Queen." : "For workers.";
}
