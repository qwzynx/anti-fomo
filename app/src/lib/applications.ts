import type { ApplicationStatus } from "./api";

/**
 * The statuses an application moves through, in order, with how each reads.
 * Rust stores the value (`db::APPLICATION_STATUSES`); the two lists must name
 * the same ten. `applied`, `interviewing`, `offer` and `rejected` are the
 * original four, so every stored value from before still reads.
 */

/** Where in the process a status sits — what the picker groups by and the colour follows. */
export type Phase = "applied" | "interviewing" | "offer" | "closed";

export interface StatusInfo {
  value: ApplicationStatus;
  label: string;
  /** What it means, for the picker's tooltip. */
  hint: string;
  phase: Phase;
  /** Still waiting on something: counted under "In play". */
  open: boolean;
  /** Filled-chip classes when this status is the current one. */
  activeClass: string;
  /** A quieter badge, for list rows and filter chips. */
  badgeClass: string;
  /** The timeline's dot. */
  dotClass: string;
}

const APPLIED = {
  activeClass: "bg-brand text-brand-fg",
  badgeClass: "bg-brand-soft text-brand-soft-fg",
  dotClass: "bg-brand",
};
const INTERVIEWING = {
  activeClass: "bg-event text-event-soft",
  badgeClass: "bg-event-soft text-event",
  dotClass: "bg-event",
};
const OFFER = {
  activeClass: "bg-job text-job-soft",
  badgeClass: "bg-job-soft text-job",
  dotClass: "bg-job",
};
const CLOSED = {
  activeClass: "bg-muted text-surface",
  badgeClass: "bg-line-soft text-muted",
  dotClass: "bg-subtle",
};

export const APPLICATION_STATUSES: readonly StatusInfo[] = [
  { value: "applied", label: "Applied", hint: "Sent, waiting to hear back", phase: "applied", open: true, ...APPLIED },
  {
    value: "screening",
    label: "Screening",
    hint: "Online assessment or recruiter call",
    phase: "applied",
    open: true,
    ...APPLIED,
  },
  {
    value: "interview_scheduled",
    label: "Interview scheduled",
    hint: "An interview is on the calendar",
    phase: "interviewing",
    open: true,
    ...INTERVIEWING,
  },
  {
    value: "interviewing",
    label: "Interviewing",
    hint: "Between rounds",
    phase: "interviewing",
    open: true,
    ...INTERVIEWING,
  },
  {
    value: "interviewed",
    label: "Interviewed",
    hint: "Interviews done, waiting on a decision",
    phase: "interviewing",
    open: true,
    ...INTERVIEWING,
  },
  { value: "offer", label: "Offer", hint: "An offer to decide on", phase: "offer", open: true, ...OFFER },
  { value: "accepted", label: "Accepted", hint: "You took the offer", phase: "offer", open: false, ...OFFER },
  { value: "rejected", label: "Rejected", hint: "They said no", phase: "closed", open: false, ...CLOSED },
  { value: "withdrawn", label: "Withdrawn", hint: "You pulled out or declined", phase: "closed", open: false, ...CLOSED },
  { value: "ghosted", label: "Ghosted", hint: "No reply, and none expected", phase: "closed", open: false, ...CLOSED },
];

/** The picker's groups, in order. */
export const PHASES: readonly { phase: Phase; label: string }[] = [
  { phase: "applied", label: "Applied" },
  { phase: "interviewing", label: "Interviews" },
  { phase: "offer", label: "Offer" },
  { phase: "closed", label: "Closed" },
];

const BY_VALUE = new Map<string, StatusInfo>(APPLICATION_STATUSES.map((s) => [s.value, s]));

export function statusInfo(status: string | null | undefined): StatusInfo | null {
  return status ? (BY_VALUE.get(status) ?? null) : null;
}

/** How a status reads; `null` (and anything this build does not know) is "Not applied". */
export function statusLabel(status: string | null | undefined): string {
  return statusInfo(status)?.label ?? "Not applied";
}

export function statusBadgeClass(status: string | null | undefined): string {
  return statusInfo(status)?.badgeClass ?? "bg-line-soft text-subtle";
}

export function statusDotClass(status: string | null | undefined): string {
  return statusInfo(status)?.dotClass ?? "bg-line";
}

/** Applied and still waiting on something: screening, interviews, an offer to answer. */
export function isInPlay(status: string | null | undefined): boolean {
  return statusInfo(status)?.open ?? false;
}

// --- filtering ---------------------------------------------------------------

/**
 * What the saved list can be narrowed to, as it appears in `?stage=`:
 * everything, saved but not applied, every application, the ones in play,
 * the closed ones, or a single status. The sidebar's Applications is
 * `?stage=active`.
 */
export type StageFilter = "any" | "none" | "tracked" | "active" | "closed" | ApplicationStatus;

const GROUPS = ["any", "none", "tracked", "active", "closed"] as const;

/** A `?stage=` value, or "any" for one this build does not know (an old bookmark, a typo). */
export function parseStage(raw: string | null | undefined): StageFilter {
  if (!raw) return "any";
  if ((GROUPS as readonly string[]).includes(raw) || BY_VALUE.has(raw)) return raw as StageFilter;
  return "any";
}

/** The filters that are about applications rather than about what was saved: the Applications view. */
export function isTrackingStage(raw: string | null | undefined): boolean {
  const stage = parseStage(raw);
  return stage !== "any" && stage !== "none";
}

export function isStatus(stage: StageFilter): stage is ApplicationStatus {
  return BY_VALUE.has(stage);
}

/** Whether a role with this status belongs under a filter. Agrees with `stageCounts`. */
export function matchesStage(status: ApplicationStatus | null, stage: StageFilter): boolean {
  const info = statusInfo(status);
  switch (stage) {
    case "any":
      return true;
    case "none":
      return info === null;
    case "tracked":
      return info !== null;
    case "active":
      return info?.open ?? false;
    case "closed":
      return info !== null && !info.open;
    default:
      return info?.value === stage;
  }
}

/**
 * How many of the given statuses each filter would keep, in one pass — one
 * map lookup per role rather than a filter per chip.
 */
export function stageCounts(statuses: Iterable<ApplicationStatus | null>): Map<StageFilter, number> {
  const counts = new Map<StageFilter, number>(GROUPS.map((g) => [g, 0]));
  const bump = (key: StageFilter) => counts.set(key, (counts.get(key) ?? 0) + 1);
  for (const status of statuses) {
    bump("any");
    const info = statusInfo(status);
    if (!info) {
      bump("none");
      continue;
    }
    bump("tracked");
    bump(info.open ? "active" : "closed");
    bump(info.value);
  }
  return counts;
}
