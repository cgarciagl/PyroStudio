import { describe, expect, it } from "vitest";
import { autoUnit, buildTimeline, daysOfRows, periodStart } from "../timeline";

const day = (text: string, rows = 1, sum = 10, values = rows) => ({ day: text, rows, values, sum });
const iso = (time: number) => new Date(time).toISOString().slice(0, 10);

describe("timeline", () => {
  it("adds up loaded rows by day and ignores what is not a date", () => {
    const dates = ["2026-01-02 10:00:00", "2026-01-01", "2026-01-02", null, "x"];
    expect(daysOfRows(dates, ["1.5", 2, null, 9, 9])).toEqual([
      { day: "2026-01-01", rows: 1, values: 1, sum: 2 },
      { day: "2026-01-02", rows: 2, values: 1, sum: 1.5 },
    ]);
  });

  it("finds the start of each period; weeks start on Monday", () => {
    const at = Date.UTC(2026, 7, 16); // Sunday
    expect((["day", "week", "month", "quarter", "year"] as const).map((u) => iso(periodStart(at, u)))).toEqual([
      "2026-08-16", "2026-08-10", "2026-08-01", "2026-07-01", "2026-01-01",
    ]);
  });

  it("fills empty periods with zero, and leaves them without average", () => {
    const days = [day("2026-01-31", 2, 30), day("2026-03-01")];
    expect(buildTimeline(days, "month", "sum").map((p) => p.value)).toEqual([30, 0, 10]);
    expect(buildTimeline(days, "month", "avg").map((p) => p.value)).toEqual([15, null, 10]);
    expect(buildTimeline(days, "month", "count").map((p) => p.value)).toEqual([2, 0, 1]);
  });

  it("is not blocked by an absurd date", () => {
    expect(buildTimeline([day("2026-01-01"), day("9999-12-31")], "day", "sum")).toHaveLength(2);
    expect(buildTimeline([], "day", "sum")).toEqual([]);
  });

  it("picks a readable period", () => {
    expect(autoUnit([day("2026-01-01"), day("2026-02-01")])).toBe("day");
    expect(autoUnit([day("2025-01-01"), day("2026-02-01")])).toBe("week");
    expect(autoUnit([day("2020-01-01"), day("2026-02-01")])).toBe("month");
    expect(autoUnit([day("1980-01-01"), day("2026-02-01")])).toBe("year");
  });
});
