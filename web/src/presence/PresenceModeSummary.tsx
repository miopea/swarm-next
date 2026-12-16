import type { OperatorPresence, PresenceMode } from "../api/presence";

/** The mode's name, as the header chip and the phone's System panel both say it. */
export function presenceModeLabel(mode: PresenceMode) {
  if (mode === "at_hive") return "At Hive";
  if (mode === "night_watch") return "Night Watch";
  return "Reachable";
}

/** Why the Hive is in its mode, as Settings and the phone's System panel both say it. */
export function presenceSourceLabel(presence: OperatorPresence | undefined) {
  if (!presence) return "Waiting for the first device observation";
  if (presence.source === "manual") return "Manual override";
  if (presence.source === "scheduled") return "Night Watch schedule";
  if (presence.source === "active_device") return "Active device detected";
  if (presence.source === "screen_locked") return "Computer lock detected";
  if (presence.source === "inactive_device") return "No active visible device";
  return "Device heartbeat expired safely";
}

/**
 * The mode written out for a phone, in its System panel. A phone draws the
 * header chip that names the mode as a bare dot, so whether the Hive is in
 * Night Watch, which decides how much Queen may do alone, could not be read
 * there. Wider, the chip says it and the CSS hides this. Nothing is shown
 * before the first presence reading.
 */
export function PresenceModeSummary({ presence }: { presence: OperatorPresence | undefined }) {
  if (!presence) return null;
  return (
    <section className={`presence-mode-summary ${presence.mode}`} aria-label="Mode">
      <p className="presence-mode-summary-title">Mode</p>
      <p className="presence-mode-detail">
        <span className="state-dot" />
        <strong>{presenceModeLabel(presence.mode)}</strong>
        <span>{presenceSourceLabel(presence)}</span>
      </p>
    </section>
  );
}
