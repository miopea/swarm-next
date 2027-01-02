import { useEffect, useId, useState, type KeyboardEvent } from "react";

import type { PlanOutlook, PlanReading, PlanUsageWindow } from "../api/usage";
import { planOutlookText } from "../shared/planOutlook";

type Props = {
  reading: PlanReading | null | undefined;
};

type Shown = { key: "seven_day" | "five_hour"; chip: string; name: string; window: PlanUsageWindow; outlook?: PlanOutlook };

/** The longest a browser timer can wait; a later reset re-arms on the next render. */
const MAX_TIMER_MS = 2_147_483_647;

/**
 * The plan's usage beside the control room's name (ADR 0238): each window the
 * plan has, and on hover or focus when each resets, the signed-in account and
 * how old the reading is. A plan without a five-hour window shows only its
 * week. Nothing is shown before any worker has read the plan.
 */
export default function PlanUsageIndicator({ reading }: Props) {
  const tooltipId = useId();
  const [now, setNow] = useState(() => Date.now());
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  const shown = currentWindows(reading, now);

  // Redraw when the next window resets, so a spent window leaves the header
  // at its reset rather than at the next unrelated refresh.
  const nextReset = shown.length ? Math.min(...shown.map(({ window }) => window.resets_at * 1000)) : undefined;
  useEffect(() => {
    if (nextReset === undefined) return undefined;
    const timer = window.setTimeout(() => setNow(Date.now()), Math.min(Math.max(nextReset - Date.now(), 0) + 1000, MAX_TIMER_MS));
    return () => window.clearTimeout(timer);
  }, [nextReset]);

  if (!reading || shown.length === 0) return null;

  const open = (hovered || focused) && !dismissed;
  const reveal = () => { setNow(Date.now()); setDismissed(false); };
  const settle = (stillHovered: boolean, stillFocused: boolean) => {
    if (!stillHovered && !stillFocused) setDismissed(false);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && open) {
      event.stopPropagation();
      setDismissed(true);
    }
  };
  const summary = shown.map(({ name, window }) => `${name} ${window.used_percent}% used`).join(", ");

  return (
    <span
      className="plan-usage"
      onPointerEnter={() => { setHovered(true); reveal(); }}
      onPointerLeave={() => { setHovered(false); settle(false, focused); }}
      onKeyDown={onKeyDown}
    >
      <button
        type="button"
        className="plan-usage-chip"
        aria-label={`Plan usage: ${summary}`}
        aria-describedby={tooltipId}
        aria-expanded={open}
        onFocus={() => { setFocused(true); reveal(); }}
        onBlur={() => { setFocused(false); settle(hovered, false); }}
        onClick={() => { setNow(Date.now()); setDismissed((current) => !current); }}
      >
        {shown.map(({ key, chip, window }) => (
          <span key={key} className="plan-usage-window" data-level={level(window.used_percent)}>
            <span className="plan-usage-label">{chip}</span>
            <span className="plan-usage-value">{window.used_percent}%</span>
          </span>
        ))}
      </button>
      <span role="tooltip" id={tooltipId} className="plan-usage-tooltip" hidden={!open}>
        {shown.map(({ key, name, window, outlook }) => (
          <span key={key} className="plan-usage-detail">
            <strong>{name}: {window.used_percent}% used</strong>
            <span>Resets {resetTime(window.resets_at, now)} · {untilReset(window.resets_at, now)}</span>
            {outlook ? <span>{planOutlookText(outlook, now)}</span> : null}
          </span>
        ))}
        {reading.account || reading.plan ? (
          <span className="plan-usage-detail">
            <strong>Signed in{reading.account ? ` as ${reading.account}` : ""}</strong>
            {reading.plan ? <span>{reading.plan} plan</span> : null}
          </span>
        ) : null}
        <span className="plan-usage-age">Updated {age(reading.read_at, now)}. Hour by hour: Settings, Plan usage.</span>
      </span>
    </span>
  );
}

/** How often the phone's summary reads the clock again, so its countdowns and age stay current. */
const SUMMARY_TICK_MS = 60_000;

/**
 * The same reading written out for a phone, in its System panel. A phone
 * hides the sidebar header that carries the chip, and it has no hover to
 * reveal the chip's details, so here they are shown as text. Nothing is shown
 * before any worker has read the plan.
 */
export function PlanUsageSummary({ reading }: Props) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), SUMMARY_TICK_MS);
    return () => window.clearInterval(timer);
  }, []);
  const shown = currentWindows(reading, now);
  if (!reading || shown.length === 0) return null;
  return (
    <section className="plan-usage-summary" aria-label="Plan usage">
      <p className="plan-usage-summary-title">Plan usage</p>
      {shown.map(({ key, name, window, outlook }) => (
        <p key={key} className="plan-usage-detail" data-level={level(window.used_percent)}>
          <strong>{name}: {window.used_percent}% used</strong>
          <span>Resets {resetTime(window.resets_at, now)} · {untilReset(window.resets_at, now)}</span>
          {outlook ? <span>{planOutlookText(outlook, now)}</span> : null}
        </p>
      ))}
      {reading.account || reading.plan ? (
        <p className="plan-usage-detail">
          <strong>Signed in{reading.account ? ` as ${reading.account}` : ""}</strong>
          {reading.plan ? <span>{reading.plan} plan</span> : null}
        </p>
      ) : null}
      <p className="plan-usage-age">Updated {age(reading.read_at, now)}</p>
    </section>
  );
}

/** The windows to show at `now`: the week first, and a window past its reset never. */
export function currentWindows(reading: PlanReading | null | undefined, now: number): Shown[] {
  if (!reading) return [];
  const shown: Shown[] = [];
  if (reading.seven_day && reading.seven_day.resets_at * 1000 > now) {
    shown.push({ key: "seven_day", chip: "Week", name: "Weekly limit", window: reading.seven_day, outlook: reading.outlook?.seven_day });
  }
  if (reading.five_hour && reading.five_hour.resets_at * 1000 > now) {
    shown.push({ key: "five_hour", chip: "5h", name: "5-hour limit", window: reading.five_hour, outlook: reading.outlook?.five_hour });
  }
  return shown;
}

function level(percent: number) {
  if (percent >= 90) return "high";
  if (percent >= 75) return "raised";
  return "normal";
}

export function resetTime(resetsAt: number, now: number) {
  const at = new Date(resetsAt * 1000);
  const sameDay = at.toDateString() === new Date(now).toDateString();
  return at.toLocaleString(undefined, sameDay
    ? { hour: "numeric", minute: "2-digit" }
    : { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" });
}

/** "in 6 d 23 h", "in 2 h 10 min", "in 4 min". */
export function untilReset(resetsAt: number, now: number) {
  const minutes = Math.max(0, Math.ceil((resetsAt * 1000 - now) / 60_000));
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  const rest = minutes % 60;
  if (days > 0) return `in ${days} d${hours ? ` ${hours} h` : ""}`;
  if (hours > 0) return `in ${hours} h${rest ? ` ${rest} min` : ""}`;
  return `in ${Math.max(rest, 1)} min`;
}

/** "just now", "3 min ago", "2 h ago", "3 d ago". */
export function age(readAt: number, now: number) {
  const seconds = Math.max(0, Math.floor(now / 1000 - readAt));
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)} h ago`;
  return `${Math.floor(seconds / 86_400)} d ago`;
}
