import { describe, expect, it } from "vitest";
import type { ApplicationEvent, ApplicationStatus } from "./api";
import {
  ago,
  agoShort,
  appliedAt,
  daysBetween,
  exactDate,
  gap,
  shortDate,
  sinceApplied,
  sinceLastChange,
  span,
} from "./elapsed";

// Every instant here is built from local-time parts, so the calendar-day
// arithmetic under test reads the same in any time zone the suite runs in.
const local = (month: number, day: number, hour = 12, minute = 0, year = 2026) =>
  new Date(year, month - 1, day, hour, minute);

let nextId = 1;
function step(status: ApplicationStatus | null, when: Date, backfilled = false): ApplicationEvent {
  return { id: nextId++, status, at: when.toISOString(), backfilled };
}

describe("daysBetween", () => {
  it("counts calendar days in local time, not 24-hour periods", () => {
    expect(daysBetween(local(11, 3, 23, 50), local(11, 4, 0, 10))).toBe(1);
    expect(daysBetween(local(11, 3, 0, 5), local(11, 3, 23, 55))).toBe(0);
    expect(daysBetween(local(11, 3), local(11, 15))).toBe(12);
  });

  it("is not thrown off by a daylight-saving change in between", () => {
    expect(daysBetween(local(3, 7), local(3, 9))).toBe(2);
    expect(daysBetween(local(10, 31), local(11, 2))).toBe(2);
  });

  it("reads ISO strings, and a time it cannot parse as no time at all", () => {
    expect(daysBetween(local(11, 3).toISOString(), local(11, 10))).toBe(7);
    expect(daysBetween("not a date", local(11, 10))).toBe(0);
  });

  it("goes negative for an instant after now", () => {
    expect(daysBetween(local(11, 5), local(11, 3))).toBe(-2);
  });
});

describe("span", () => {
  it("says days for a month, then weeks, months and years", () => {
    expect(span(0)).toBe("0 days");
    expect(span(1)).toBe("1 day");
    expect(span(12)).toBe("12 days");
    expect(span(30)).toBe("30 days");
    expect(span(31)).toBe("4 weeks");
    expect(span(45)).toBe("6 weeks");
    expect(span(90)).toBe("3 months");
    expect(span(200)).toBe("7 months");
    expect(span(365)).toBe("1 year");
    expect(span(800)).toBe("2 years");
  });

  it("never reads a negative span", () => {
    expect(span(-3)).toBe("0 days");
  });
});

describe("ago and agoShort", () => {
  const now = local(11, 30, 9);

  it("names today and yesterday, and counts back from there", () => {
    expect(ago(local(11, 30, 8), now)).toBe("today");
    expect(ago(local(11, 29, 23), now)).toBe("yesterday");
    expect(ago(local(11, 18), now)).toBe("12 days ago");
    expect(ago(local(10, 1), now)).toBe("8 weeks ago");
  });

  it("reads a clock that ran backwards as today", () => {
    expect(ago(local(12, 1), now)).toBe("today");
    expect(agoShort(local(12, 1), now)).toBe("today");
  });

  it("fits a list row", () => {
    expect(agoShort(local(11, 30, 1), now)).toBe("today");
    expect(agoShort(local(11, 29), now)).toBe("1d");
    expect(agoShort(local(11, 18), now)).toBe("12d");
    expect(agoShort(local(10, 1), now)).toBe("8w");
    expect(agoShort(local(5, 1), now)).toBe("7mo");
    expect(agoShort(local(11, 1, 12, 0, 2024), now)).toBe("2y");
  });
});

describe("gap", () => {
  it("says how long a step came after the one before it", () => {
    expect(gap(local(11, 3, 9), local(11, 3, 17))).toBe("same day");
    expect(gap(local(11, 3, 23), local(11, 4, 1))).toBe("next day");
    expect(gap(local(11, 3), local(11, 12))).toBe("9 days later");
  });
});

describe("dates", () => {
  it("leaves the year off a date in this one, and puts it on any other", () => {
    const now = local(1, 5);
    expect(shortDate(local(1, 3), now)).not.toContain("2026");
    expect(shortDate(local(1, 3), now)).toContain("3");
    expect(shortDate(local(11, 12, 12, 0, 2025), now)).toContain("2025");
  });

  it("gives the exact instant down to the minute", () => {
    const exact = exactDate(local(11, 12, 14, 15));
    expect(exact).toContain("2026");
    expect(exact).toMatch(/15/);
  });

  it("says nothing about an instant it cannot read", () => {
    expect(shortDate("garbage")).toBe("");
    expect(exactDate("garbage")).toBe("");
  });
});

describe("time since applying", () => {
  const now = local(11, 30);

  it("counts from the first Applied", () => {
    const history = [
      step("applied", local(11, 3)),
      step("interview_scheduled", local(11, 12)),
      step("applied", local(11, 14)),
    ];
    expect(appliedAt(history)).toBe(history[0].at);
    expect(sinceApplied(history, now)).toBe("27 days since you applied");
  });

  it("starts over after a reset to not applied", () => {
    const history = [step("applied", local(11, 3)), step(null, local(11, 3)), step("applied", local(11, 18))];
    expect(sinceApplied(history, now)).toBe("12 days since you applied");
  });

  it("says today and yesterday in words", () => {
    expect(sinceApplied([step("applied", local(11, 30, 8))], now)).toBe("Applied today");
    expect(sinceApplied([step("applied", local(11, 29))], now)).toBe("Applied yesterday");
  });

  it("does not guess when the record never saw it applied", () => {
    // Tracked from before history was kept, already interviewing.
    expect(appliedAt([step("interviewing", local(11, 12), true)])).toBeNull();
    expect(sinceApplied([step("interviewing", local(11, 12), true)], now)).toBeNull();
    // Applied, then set back to not applied.
    expect(sinceApplied([step("applied", local(11, 3)), step(null, local(11, 4))], now)).toBeNull();
    expect(sinceApplied([], now)).toBeNull();
  });
});

describe("time since the last change", () => {
  const now = local(11, 30);

  it("measures from the latest step", () => {
    const history = [step("applied", local(11, 3)), step("interviewed", local(11, 21))];
    expect(sinceLastChange(history, now)).toBe("No change in 9 days");
    expect(sinceLastChange([step("applied", local(11, 30, 7))], now)).toBe("Updated today");
    expect(sinceLastChange([step("applied", local(11, 29))], now)).toBe("Updated yesterday");
  });

  it("has nothing to say with no history", () => {
    expect(sinceLastChange([], now)).toBeNull();
  });
});
