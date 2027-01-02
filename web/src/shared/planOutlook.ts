import type { PlanOutlook } from "../api/usage";

const QUARTER_HOUR = 900;

/** "2%", "0.4%". The API gives tenths of a point. */
export function planPoints(points: number): string {
  return `${Number.isInteger(points) ? points : points.toFixed(1)}%`;
}

function stretch(seconds: number): string {
  const hours = Math.round(seconds / 3600);
  if (seconds < 5_400) {
    const minutes = Math.round(seconds / 60);
    return minutes > 55 ? "hour" : `${minutes} minutes`;
  }
  return `${hours} hours`;
}

/** Rounded to a quarter of an hour: it is an estimate, and a minute would say otherwise. */
function roughTime(at: number, now: number): string {
  const time = new Date(Math.round(at / QUARTER_HOUR) * QUARTER_HOUR * 1000);
  const sameDay = time.toDateString() === new Date(now).toDateString();
  return time.toLocaleString(undefined, sameDay
    ? { hour: "numeric", minute: "2-digit" }
    : { weekday: "short", hour: "numeric", minute: "2-digit" });
}

/** Whether a limit lasts, in a sentence (ADR 0365). Always called an estimate when it is one. */
export function planOutlookText(outlook: PlanOutlook, now: number): string {
  switch (outlook.state) {
    case "runs_out": {
      const pace = `At the pace of the last ${stretch(outlook.over_seconds)} (${planPoints(outlook.points_per_hour)} an hour)`;
      return outlook.at * 1000 <= now
        ? `Estimate: about to run out. ${pace}, it would be used up by now.`
        : `Estimate: runs out around ${roughTime(outlook.at, now)}, before it resets. ${pace}.`;
    }
    case "lasts_until_reset":
      return `Estimate: lasts until it resets. At the pace of the last ${stretch(outlook.over_seconds)} (${planPoints(outlook.points_per_hour)} an hour).`;
    case "used_up":
      return "Used up until it resets.";
    case "no_recent_reading":
      return "No estimate: nothing has been read in the last hour.";
    case "too_few_readings":
      return "No estimate yet: too few readings.";
  }
}
