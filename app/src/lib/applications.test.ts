import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { ApplicationStatus } from "./api";
import {
  APPLICATION_STATUSES,
  isInPlay,
  isTrackingStage,
  matchesStage,
  parseStage,
  stageCounts,
  statusLabel,
  type StageFilter,
} from "./applications";

describe("the status list", () => {
  it("names the same statuses as Rust, in the same order", () => {
    const rust = readFileSync(new URL("../../src-tauri/src/db.rs", import.meta.url), "utf8");
    const block = /pub const APPLICATION_STATUSES: \[&str; \d+\] = \[([^\]]*)\]/.exec(rust)?.[1];
    expect(block).toBeDefined();
    const names = [...(block ?? "").matchAll(/"([a-z_]+)"/g)].map((m) => m[1]);
    expect(APPLICATION_STATUSES.map((s) => s.value)).toEqual(names);
  });

  it("still reads every value the tracker stored before", () => {
    expect(statusLabel("applied")).toBe("Applied");
    expect(statusLabel("interviewing")).toBe("Interviewing");
    expect(statusLabel("offer")).toBe("Offer");
    expect(statusLabel("rejected")).toBe("Rejected");
  });

  it("reads nothing, or a value it does not know, as not applied", () => {
    expect(statusLabel(null)).toBe("Not applied");
    expect(statusLabel("hired")).toBe("Not applied");
  });

  it("counts an application in play until it is decided", () => {
    const open = APPLICATION_STATUSES.filter((s) => isInPlay(s.value)).map((s) => s.value);
    expect(open).toEqual(["applied", "screening", "interview_scheduled", "interviewing", "interviewed", "offer"]);
    expect(isInPlay(null)).toBe(false);
  });
});

describe("stage filters", () => {
  it("parses the URL's value, falling back to everything", () => {
    expect(parseStage(null)).toBe("any");
    expect(parseStage("active")).toBe("active");
    expect(parseStage("interview_scheduled")).toBe("interview_scheduled");
    expect(parseStage("hired")).toBe("any");
  });

  it("treats every application filter as the Applications view", () => {
    expect(isTrackingStage("active")).toBe(true);
    expect(isTrackingStage("closed")).toBe(true);
    expect(isTrackingStage("ghosted")).toBe(true);
    expect(isTrackingStage("tracked")).toBe(true);
    expect(isTrackingStage("none")).toBe(false);
    expect(isTrackingStage(null)).toBe(false);
    expect(isTrackingStage("nonsense")).toBe(false);
  });

  it("matches groups and single statuses", () => {
    expect(matchesStage(null, "none")).toBe(true);
    expect(matchesStage("applied", "none")).toBe(false);
    expect(matchesStage("offer", "active")).toBe(true);
    expect(matchesStage("accepted", "active")).toBe(false);
    expect(matchesStage("accepted", "closed")).toBe(true);
    expect(matchesStage("ghosted", "closed")).toBe(true);
    expect(matchesStage(null, "closed")).toBe(false);
    expect(matchesStage("interviewed", "interviewed")).toBe(true);
    expect(matchesStage("interviewed", "interviewing")).toBe(false);
  });

  it("counts exactly what each filter keeps", () => {
    const statuses: (ApplicationStatus | null)[] = [
      null,
      null,
      "applied",
      "screening",
      "interviewed",
      "offer",
      "accepted",
      "rejected",
      "ghosted",
      "ghosted",
    ];
    const counts = stageCounts(statuses);
    const keys: StageFilter[] = ["any", "none", "tracked", "active", "closed", ...APPLICATION_STATUSES.map((s) => s.value)];
    for (const key of keys) {
      const kept = statuses.filter((s) => matchesStage(s, key)).length;
      expect(counts.get(key) ?? 0, key).toBe(kept);
    }
    expect(counts.get("active")).toBe(4);
    expect(counts.get("closed")).toBe(4);
    expect(counts.get("ghosted")).toBe(2);
  });
});
