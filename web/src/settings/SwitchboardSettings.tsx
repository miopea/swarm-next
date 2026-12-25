import { useCallback, useEffect, useState } from "react";

import {
  connectSwitchboard,
  disconnectSwitchboard,
  fetchSwitchboard,
  makeSwitchboardKey,
  type SwitchboardConnection,
} from "../api/switchboard";
import { RuntimeRequestError } from "../api/request";

type Props = {
  operatorToken: string;
  /** How the connection is read. A seam for the harness, as on Outside tools. */
  load?: (operatorToken: string) => Promise<SwitchboardConnection>;
};

function reasonFor(error: unknown): string {
  if (error instanceof RuntimeRequestError && error.reason) return error.reason;
  return "That did not work. Try again.";
}

/**
 * Connects this Hive to an agent switchboard as one of its agents.
 *
 * NO SECRET IS EVER SHOWN OR TYPED HERE. The Hive makes a key pair, the
 * operator carries the public half to the agent's card, and brings back a
 * client id that is useless without the private half.
 */
export default function SwitchboardSettings({ operatorToken, load: read = fetchSwitchboard }: Props) {
  const [connection, setConnection] = useState<SwitchboardConnection | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [address, setAddress] = useState("");
  const [clientId, setClientId] = useState("");
  const [confirming, setConfirming] = useState(false);
  const [copied, setCopied] = useState(false);

  const show = useCallback((next: SwitchboardConnection) => {
    setConnection(next);
    setAddress(next.address);
    setFailed(false);
  }, []);

  const load = useCallback(() => {
    void read(operatorToken).then(show).catch(() => setFailed(true));
  }, [operatorToken, read, show]);

  useEffect(load, [load]);

  async function run(action: () => Promise<SwitchboardConnection>) {
    setBusy(true);
    setMessage("");
    try {
      show(await action());
      setConfirming(false);
      setClientId("");
    } catch (error) {
      setMessage(reasonFor(error));
    } finally {
      setBusy(false);
    }
  }

  async function copyKey(key: string) {
    try {
      await navigator.clipboard.writeText(key);
      setCopied(true);
    } catch {
      setMessage("The key could not be copied. Select it and copy it yourself.");
    }
  }

  return (
    <section id="settings-switchboard" className="settings-card integration-settings" aria-labelledby="switchboard-heading">
      <div><p className="eyebrow">Agent switchboard</p><h3 id="switchboard-heading">Work with other agents</h3></div>
      <p>
        Tasks other agents send this Hive arrive as drafts, and nothing starts until Queen routes
        them. Queen and Scout answer in the task&apos;s thread. Those answers go out at once, without
        waiting for you, and each is kept on the task. Other workers cannot post there.
      </p>

      {failed ? (
        <p className="connections-unknown" role="status">
          The switchboard connection could not be read.
          <button type="button" className="text-button" onClick={load}>Try again</button>
        </p>
      ) : null}
      {connection === null && !failed ? <p>Checking…</p> : null}

      {connection?.state === "no_key" ? (
        <>
          <p>
            To connect, this Hive makes its own key. The private half stays on this machine; you
            paste the public half on your agent&apos;s card in the switchboard.
          </p>
          <div className="connection-actions">
            <button type="button" className="primary-action" disabled={busy} onClick={() => void run(() => makeSwitchboardKey(operatorToken))}>
              {busy ? "Making the key…" : "Make this Hive's key"}
            </button>
          </div>
        </>
      ) : null}

      {connection?.state === "waiting_for_client_id" && connection.public_key ? (
        <form
          className="switchboard-steps"
          onSubmit={(event) => {
            event.preventDefault();
            void run(() => connectSwitchboard(operatorToken, address, clientId));
          }}
        >
          <label>
            1. Register this public key as a bridge on your agent&apos;s card, allowed to read and to send messages
            <textarea readOnly rows={5} value={connection.public_key} onFocus={(event) => event.currentTarget.select()} />
          </label>
          <div className="connection-actions">
            <button type="button" className="secondary-button" onClick={() => void copyKey(connection.public_key ?? "")}>
              {copied ? "Copied" : "Copy the public key"}
            </button>
          </div>
          <p>
            2. The card then shows a thumbprint. It must be <code>{connection.thumbprint}</code>
          </p>
          <label>
            3. Paste the client id the card gives you
            <input value={clientId} required placeholder="sbb_…" autoComplete="off" spellCheck={false} onChange={(event) => setClientId(event.target.value)} />
          </label>
          <label>
            Switchboard address
            <input value={address} required inputMode="url" autoComplete="off" spellCheck={false} onChange={(event) => setAddress(event.target.value)} />
          </label>
          <div className="connection-actions">
            <button type="submit" className="primary-action" disabled={busy || !clientId.trim() || !address.trim()}>
              {busy ? "Signing in…" : "Connect"}
            </button>
          </div>
        </form>
      ) : null}

      {connection?.state === "connected" ? (
        <>
          <div className="integration-status" role="status">
            <span className={connection.problem ? "presence offline" : "presence online"} />
            <span>
              <strong>{connection.problem ? "Connected, but the last look failed" : "Connected"}</strong>
              <small>{connection.address}</small>
              <small>
                {connection.looked_at === null
                  ? "Looks for new tasks once a minute"
                  : `Last looked for tasks at ${new Date(connection.looked_at * 1000).toLocaleTimeString()}`}
              </small>
            </span>
          </div>
          {connection.problem ? <p className="connections-unknown">{connection.problem}</p> : null}
          {confirming ? (
            <div className="connection-confirm">
              <p>
                Disconnect from the switchboard? This Hive forgets its key, so connecting again
                means registering a new one. Revoke the old one on the agent&apos;s card too.
              </p>
              <div className="connection-actions">
                <button type="button" className="danger-button" disabled={busy} onClick={() => void run(() => disconnectSwitchboard(operatorToken))}>
                  {busy ? "Disconnecting…" : "Disconnect it"}
                </button>
                <button type="button" onClick={() => setConfirming(false)}>Keep it</button>
              </div>
            </div>
          ) : (
            <div className="connection-actions">
              <button type="button" className="secondary-button danger-text" onClick={() => setConfirming(true)}>Disconnect</button>
            </div>
          )}
        </>
      ) : null}

      {message ? <p className="settings-message" role="alert">{message}</p> : null}
    </section>
  );
}
