import { useCallback, useState } from "react";
import { fetchPromptPasses, setPromptPass, type PromptPassKind, type PromptPasses } from "../api";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

const KINDS: readonly { kind: PromptPassKind; name: string; what: string }[] = [
  {
    kind: "artifact_reads",
    name: "Reading and listing artifacts",
    what: "A worker opens and lists artifact pages without asking you. Some pages Claude opens only on your own yes, such as a public one from another organization: Swarm's yes is refused there, and the worker's next try asks you. Publishing, changing or deleting one still asks you.",
  },
  {
    kind: "read_only_commands",
    name: "Commands that only read",
    what: "Simple commands that list, show or search files. Claude's own check must say that one only reads. One that names a hidden file, a password or a key still asks you, and so does any with a wildcard. A search through a whole folder can still show what is in its hidden files.",
  },
];

/**
 * The permission prompts that pass without asking the operator (ADR 0276).
 *
 * Each is off until they turn it on here, with their own login: no worker, and
 * not Queen, can answer a prompt for them. A worker's mod asks at each prompt,
 * so turning one off holds from the next prompt on.
 */
export default function PromptPassSettings({ operatorToken }: { operatorToken: string }) {
  const [passes, setPasses] = useState<PromptPasses>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      setPasses(await fetchPromptPasses(operatorToken, signal));
      setError(undefined);
    } catch {
      if (!signal.aborted) setError("Could not load which prompts pass. It will retry.");
    }
  }, [operatorToken]);
  useVisiblePolling(load, true, null);

  async function choose(kind: PromptPassKind, enabled: boolean) {
    setSaving(true);
    setError(undefined);
    try {
      setPasses(await setPromptPass(operatorToken, kind, enabled));
    } catch {
      setError("The change was not saved. Try again.");
    } finally {
      setSaving(false);
    }
  }

  return (
    <section id="settings-prompt-passes" className="settings-card prompt-pass-settings" aria-labelledby="prompt-passes-heading">
      <div><p className="eyebrow">Permission prompts</p><h3 id="prompt-passes-heading">Let these pass without asking you</h3></div>
      {KINDS.map(({ kind, name, what }) => {
        const pass = passes?.[kind];
        const times = pass?.passed_in_7_days ?? 0;
        return (
          <label key={kind} className="worker-autostart">
            <input type="checkbox" checked={pass?.enabled ?? false} disabled={pass === undefined || saving} onChange={(event) => void choose(kind, event.target.checked)} />
            <span>
              <strong>{name}</strong>
              <small>{what}</small>
              {times > 0 && <small>Swarm said yes {times === 1 ? "once" : `${times} times`} in the last 7 days, including any Claude then refused.</small>}
            </span>
          </label>
        );
      })}
      <small className="prompt-pass-detail">Every other prompt asks you, and Swarm answers no if nobody has in 30 minutes. A question a worker asks you always waits for you, and so does a prompt to start a helper.</small>
      <small className="prompt-pass-detail">Turning one off holds from the next prompt. Workers that started before the latest worker engine update keep asking until they restart.</small>
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
