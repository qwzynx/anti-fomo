/**
 * Dates and durations for the application tracker: "Nov 12", "9 days ago",
 * "12 days since you applied", "no change in 9 days".
 *
 * Pure, and measured in *calendar days in local time*, because that is how a
 * person counts them: something done at 23:50 last night was "yesterday" at
 * 00:10, not "10 minutes ago", and an application sent on Monday was sent
 * three days ago on Thursday whatever the hour. The formatters are built once
 * at module scope — an `Intl` constructor per call is tens of microseconds.
 */

import type { ApplicationEvent } from "./api";

const DAY_MS = 86_400_000;

const SAME_YEAR = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });
const OTHER_YEAR = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" });
const EXACT = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

type When = string | number | Date;

/**
 * Whole calendar days from `then` to `now`, in local time. Negative when
 * `then` is later (a clock that moved backwards); callers read that as today.
 * Midnights are compared through `Date.UTC`, so a DST change in between is
 * not an hour that rounds the wrong way.
 */
export function daysBetween(then: When, now: When = Date.now()): number {
  const a = new Date(then);
  const b = new Date(now);
  if (Number.isNaN(a.getTime()) || Number.isNaN(b.getTime())) return 0;
  const from = Date.UTC(a.getFullYear(), a.getMonth(), a.getDate());
  const to = Date.UTC(b.getFullYear(), b.getMonth(), b.getDate());
  return Math.round((to - from) / DAY_MS);
}

function plural(n: number, unit: string): string {
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

/**
 * A number of days as a span: days for a month, then weeks, then months,
 * then years — "12 days", "6 weeks", "4 months", "1 year". Precise where a
 * day still matters (a follow-up after a week) and rounder where it does not.
 */
export function span(days: number): string {
  const d = Math.max(0, Math.round(days));
  if (d < 31) return plural(d, "day");
  if (d < 90) return plural(Math.floor(d / 7), "week");
  if (d < 365) return plural(Math.round(d / 30.44), "month");
  return plural(Math.floor(d / 365), "year");
}

/** "today", "yesterday", "12 days ago", "6 weeks ago". */
export function ago(then: When, now: When = Date.now()): string {
  const d = daysBetween(then, now);
  if (d <= 0) return "today";
  if (d === 1) return "yesterday";
  return `${span(d)} ago`;
}

/** The same, for a list row's narrow tail: "today", "1d", "12d", "6w", "4mo", "1y". */
export function agoShort(then: When, now: When = Date.now()): string {
  const d = Math.max(0, daysBetween(then, now));
  if (d === 0) return "today";
  if (d < 31) return `${d}d`;
  if (d < 90) return `${Math.floor(d / 7)}w`;
  if (d < 365) return `${Math.round(d / 30.44)}mo`;
  return `${Math.floor(d / 365)}y`;
}

/** How long one step came after the one before it: "same day", "next day", "9 days later". */
export function gap(from: When, to: When): string {
  const d = daysBetween(from, to);
  if (d <= 0) return "same day";
  if (d === 1) return "next day";
  return `${span(d)} later`;
}

/** "Nov 12", with the year only when it is not this one: "Nov 12, 2025". */
export function shortDate(then: When, now: When = Date.now()): string {
  const d = new Date(then);
  if (Number.isNaN(d.getTime())) return "";
  return (d.getFullYear() === new Date(now).getFullYear() ? SAME_YEAR : OTHER_YEAR).format(d);
}

/** The exact instant, for a tooltip: "Nov 12, 2026, 2:15 PM". */
export function exactDate(then: When): string {
  const d = new Date(then);
  return Number.isNaN(d.getTime()) ? "" : EXACT.format(d);
}

/**
 * The steps since the application was last set back to "not applied" —
 * a reset starts the count over, so a slip that was cleared does not date
 * the real application.
 */
function currentRun(history: readonly ApplicationEvent[]): readonly ApplicationEvent[] {
  let start = 0;
  for (let i = 0; i < history.length; i++) if (history[i].status === null) start = i + 1;
  return history.slice(start);
}

/**
 * When the reader marked it Applied, if the record says: the first Applied
 * of the current run. `null` when it never was — a role tracked straight
 * into "Interviewing", or one whose earlier steps predate the history —
 * rather than a date that would only be a guess.
 */
export function appliedAt(history: readonly ApplicationEvent[]): string | null {
  return currentRun(history).find((e) => e.status === "applied")?.at ?? null;
}

/** "Applied today", "Applied yesterday", "12 days since you applied"; `null` when unknown. */
export function sinceApplied(history: readonly ApplicationEvent[], now: When = Date.now()): string | null {
  const at = appliedAt(history);
  if (!at) return null;
  const d = daysBetween(at, now);
  if (d <= 0) return "Applied today";
  if (d === 1) return "Applied yesterday";
  return `${span(d)} since you applied`;
}

/** "Updated today", "Updated yesterday", "No change in 9 days"; `null` with no history. */
export function sinceLastChange(history: readonly ApplicationEvent[], now: When = Date.now()): string | null {
  const last = history.at(-1);
  if (!last) return null;
  const d = daysBetween(last.at, now);
  if (d <= 0) return "Updated today";
  if (d === 1) return "Updated yesterday";
  return `No change in ${span(d)}`;
}
