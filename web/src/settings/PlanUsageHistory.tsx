import { useCallback, useState } from "react";

import { fetchPlanHistory, type PlanHistory, type PlanHour, type PlanWindowHistory } from "../api/usage";
import { age, resetTime, untilReset } from "../controlRoom/PlanUsageIndicator";
import { useVisiblePolling } from "../runtime/useVisiblePolling";
import { planOutlookText, planPoints } from "../shared/planOutlook";

const WEEK_SECONDS = 7 * 86_400;
const FIVE_HOURS_SECONDS = 5 * 3600;
const RECENT_HOURS = 12;
const REFRESH_MS = 60_000;

/**
 * How fast the plan is being used (ADR 0365): each recent hour, each day of
 * the week so far, and whether the limit lasts until it resets.
 *
 * The percentage is the account's, so use on another machine or in the Claude
 * app is in it. The card below says which worker used what.
 */
export default function PlanUsageHistory({ operatorToken }: { operatorToken: string }) {
  const [history, setHistory] = useState<PlanHistory>();
  const [failed, setFailed] = useState(false);
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      setHistory(await fetchPlanHistory(operatorToken, signal));
      setFailed(false);
    } catch {
      setFailed(true);
    }
  }, [operatorToken]);
  useVisiblePolling(load, Boolean(operatorToken), REFRESH_MS);
  const now = Date.now();

  return (
    <section id="settings-plan-usage" className="settings-card plan-history" aria-labelledby="plan-usage-heading">
      <div>
        <p className="eyebrow">Plan usage</p>
        <h3 id="plan-usage-heading">How fast your plan is going</h3>
      </div>
      <p className="usage-note">
        The percentage Claude reports for the whole account, so use on another machine or in the
        Claude app counts too. Swarm reads it while a Claude worker is working.
      </p>
      {failed && !history ? <p role="alert" className="usage-empty">Plan usage could not be read. This will try again on its own.</p> : null}
      {history && !history.seven_day && !history.five_hour
        ? <p className="usage-empty">No reading yet since the limit last reset. This fills in once a Claude worker has answered.</p> : null}
      {history?.seven_day ? <PlanWindow name="Weekly limit" history={history.seven_day} length={WEEK_SECONDS} now={now} days /> : null}
      {history?.five_hour ? <PlanWindow name="5-hour limit" history={history.five_hour} length={FIVE_HOURS_SECONDS} now={now} /> : null}
    </section>
  );
}

function PlanWindow({ name, history, length, now, days = false }: {
  name: string; history: PlanWindowHistory; length: number; now: number; days?: boolean;
}) {
  const startedLate = history.recorded_from > history.resets_at - length;
  // The hours before the limit began belong to the one before it.
  const firstHour = Math.floor((history.resets_at - length) / 3600) * 3600;
  const recent = recentHours(history.hours, now, RECENT_HOURS).filter(({ startsAt }) => startsAt >= firstHour);
  const spread = recent.some(({ hour }) => hour?.spread);
  return (
    <div className="plan-history-window">
      <div className="usage-headline">
        <strong>{history.used_percent}%</strong>
        <span>of the {name.toLowerCase()} used</span>
        <small>Resets {resetTime(history.resets_at, now)} · {untilReset(history.resets_at, now)}</small>
      </div>
      <p className="plan-history-outlook">{planOutlookText(history.outlook, now)}</p>
      <h4>{days ? `Last ${RECENT_HOURS} hours` : "By hour"}, percent of the limit</h4>
      <HourColumns hours={recent} />
      {spread ? <p className="usage-note">Paler hours: no worker was reading then, so what was used is shared out evenly.</p> : null}
      {days ? (
        <>
          <h4>This week, by day</h4>
          <DayBars hours={history.hours} now={now} />
        </>
      ) : null}
      <p className="usage-freshness">
        Read {age(history.read_at, now)}.
        {startedLate ? ` Readings start ${resetTime(history.recorded_from, now)}; use before then is not broken down.` : ""}
      </p>
    </div>
  );
}

type Slot = { startsAt: number; hour?: PlanHour };

/** The clock hours up to this one. An hour with no reading keeps its place, empty. */
export function recentHours(hours: PlanHour[], now: number, count: number): Slot[] {
  const current = Math.floor(now / 3_600_000) * 3600;
  const byStart = new Map(hours.map((hour) => [hour.starts_at, hour]));
  return Array.from({ length: count }, (_, index) => {
    const startsAt = current - (count - 1 - index) * 3600;
    return { startsAt, hour: byStart.get(startsAt) };
  });
}

const hourName = (startsAt: number) => new Date(startsAt * 1000).toLocaleTimeString(undefined, { hour: "numeric" });

function HourColumns({ hours }: { hours: Slot[] }) {
  const peak = Math.max(1, ...hours.map(({ hour }) => hour?.points ?? 0));
  return (
    <ol className="plan-hours">
      {hours.map(({ startsAt, hour }, index) => {
        const value = hour ? planPoints(hour.points) : "no reading";
        return (
          <li key={startsAt} title={`${hourName(startsAt)}: ${value}${hour?.spread ? ", shared out evenly" : ""}`}>
            <span className="sr-only">{hourName(startsAt)}: {value}</span>
            <span className="plan-hour-plot" aria-hidden="true">
              <span className="plan-hour-value">{hour ? hour.points : "–"}</span>
              <span className="plan-hour-bar" data-spread={hour?.spread || undefined} style={{ height: `${((hour?.points ?? 0) / peak) * 72}%` }} />
            </span>
            <span className="plan-hour-name" aria-hidden="true">{(hours.length - 1 - index) % 3 === 0 ? hourName(startsAt) : ""}</span>
          </li>
        );
      })}
    </ol>
  );
}

/** Each local day's points, oldest first. */
export function byDay(hours: PlanHour[], now: number): { day: string; points: number }[] {
  const today = new Date(now).toDateString();
  const days = new Map<string, { day: string; points: number }>();
  for (const hour of hours) {
    const at = new Date(hour.starts_at * 1000);
    const key = at.toDateString();
    const entry = days.get(key) ?? {
      day: key === today ? "Today" : at.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" }),
      points: 0,
    };
    entry.points += hour.points;
    days.set(key, entry);
  }
  return [...days.values()].map(({ day, points }) => ({ day, points: Math.round(points * 10) / 10 }));
}

function DayBars({ hours, now }: { hours: PlanHour[]; now: number }) {
  const days = byDay(hours, now);
  const peak = Math.max(1, ...days.map(({ points }) => points));
  return (
    <ol className="plan-days">
      {days.map(({ day, points }) => (
        <li key={day}>
          <span>{day}</span>
          <span className="plan-day-bar" aria-hidden="true"><span style={{ width: `${(points / peak) * 100}%` }} /></span>
          <strong>{planPoints(points)}</strong>
        </li>
      ))}
    </ol>
  );
}
