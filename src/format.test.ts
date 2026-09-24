import { describe, expect, it } from "vitest";
import { countdown, fmtCost, fmtShare, fmtTokens, modelDisplay, modelFamily, relTime, severity, severityWord } from "./format";

describe("fmtTokens", () => {
  it("uses three significant digits and keeps integer zeros", () => {
    expect(fmtTokens(0)).toBe("0");
    expect(fmtTokens(842)).toBe("842");
    expect(fmtTokens(1280)).toBe("1.28K");
    expect(fmtTokens(12900)).toBe("12.9K");
    expect(fmtTokens(20000)).toBe("20K");
    expect(fmtTokens(100000)).toBe("100K");
    expect(fmtTokens(250000)).toBe("250K");
    expect(fmtTokens(342000)).toBe("342K");
    expect(fmtTokens(1200000)).toBe("1.2M");
    expect(fmtTokens(12900000)).toBe("12.9M");
    expect(fmtTokens(120000000)).toBe("120M");
    expect(fmtTokens(1280000000)).toBe("1.28B");
    expect(fmtTokens(15741994190)).toBe("15.7B");
  });
  it("rolls over instead of printing 1000K", () => {
    expect(fmtTokens(999999)).toBe("1M");
    expect(fmtTokens(999600000)).toBe("1B");
  });
});

describe("fmtCost / fmtShare", () => {
  it("formats money", () => {
    expect(fmtCost(0)).toBe("$0.00");
    expect(fmtCost(0.004)).toBe("<$0.01");
    expect(fmtCost(58.2)).toBe("$58.20");
    expect(fmtCost(1240.4)).toBe("$1,240");
  });
  it("formats shares", () => {
    expect(fmtShare(0, 100)).toBe("—");
    expect(fmtShare(1, 0)).toBe("—");
    expect(fmtShare(0.4, 100)).toBe("<1%");
    expect(fmtShare(97, 100)).toBe("97%");
  });
});

describe("countdown / relTime", () => {
  const now = 1_700_000_000_000; // ms
  const at = (secAhead: number) => now / 1000 + secAhead;
  it("counts down the 5-hour window", () => {
    expect(countdown(at(30), now, "session")).toBe("Resets in <1m");
    expect(countdown(at(38 * 60), now, "session")).toBe("Resets in 38m");
    expect(countdown(at(2 * 3600 + 14 * 60), now, "session")).toBe("Resets in 2h 14m");
  });
  it("pads weekly minutes under a day and names the day beyond it", () => {
    expect(countdown(at(18 * 3600 + 5 * 60), now, "weekly")).toBe("Resets in 18h 05m");
    expect(countdown(at(3 * 86400), now, "weekly")).toMatch(/^Resets \S+/);
  });
  it("dates a weekly reset that lands on today's weekday next week", () => {
    const next = new Date((now / 1000 + 6 * 86400 + 20 * 3600) * 1000);
    expect(countdown(at(6 * 86400 + 20 * 3600), now, "weekly")).toContain(String(next.getDate()));
  });
  it("describes age", () => {
    expect(relTime(now / 1000 - 10, now)).toBe("just now");
    expect(relTime(now / 1000 - 12 * 60, now)).toBe("12 min ago");
    expect(relTime(now / 1000 - 3 * 3600, now)).toBe("3 h ago");
  });
});

describe("models", () => {
  it("derives display names and families", () => {
    expect(modelDisplay("claude-opus-5")).toBe("Opus 5");
    expect(modelDisplay("claude-opus-4-8")).toBe("Opus 4.8");
    expect(modelDisplay("claude-fable-5-1")).toBe("Fable 5.1");
    expect(modelDisplay("claude-sonnet-4-5-20250929")).toBe("Sonnet 4.5");
    expect(modelDisplay("gpt-5")).toBe("gpt-5");
    expect(modelFamily("claude-mythos-5-1")).toBe("fable");
    expect(modelFamily("claude-haiku-4-5")).toBe("haiku");
    expect(modelFamily("something")).toBe("other");
  });
});

describe("severity", () => {
  it("maps thresholds", () => {
    expect(severity(79.9)).toBe("normal");
    expect(severity(80)).toBe("warn");
    expect(severity(95)).toBe("critical");
    expect(severityWord(50)).toBe("");
    expect(severityWord(80)).toBe("Near limit");
    expect(severityWord(95)).toBe("Almost out");
    expect(severityWord(100)).toBe("Limit reached");
    expect(severityWord(112)).toBe("Over limit");
  });
});
