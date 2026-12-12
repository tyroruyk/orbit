import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  DEFAULT_THRESHOLD_PERCENT,
  MAX_THRESHOLD_PERCENT,
  MIN_THRESHOLD_PERCENT,
  autoCompactDescription,
  autoCompactLabel,
  clampAutoCompactThreshold,
  defaultAutoCompactPolicy,
  normalizeAutoCompactPolicy,
} from "./autoCompact.ts";

describe("clampAutoCompactThreshold", () => {
  it("leaves a value inside the range alone", () => {
    assert.equal(clampAutoCompactThreshold(75), 75);
    assert.equal(clampAutoCompactThreshold(MIN_THRESHOLD_PERCENT), 50);
    assert.equal(clampAutoCompactThreshold(MAX_THRESHOLD_PERCENT), 95);
  });

  it("clamps a value below the range up", () => {
    assert.equal(clampAutoCompactThreshold(0), 50);
    assert.equal(clampAutoCompactThreshold(49), 50);
    assert.equal(clampAutoCompactThreshold(-100), 50);
  });

  it("clamps a value above the range down", () => {
    assert.equal(clampAutoCompactThreshold(96), 95);
    assert.equal(clampAutoCompactThreshold(1000), 95);
  });

  it("rounds a fractional value", () => {
    assert.equal(clampAutoCompactThreshold(62.4), 62);
    assert.equal(clampAutoCompactThreshold(62.6), 63);
  });

  it("falls back to the default for a value that is not a number", () => {
    assert.equal(clampAutoCompactThreshold(Number.NaN), DEFAULT_THRESHOLD_PERCENT);
    assert.equal(clampAutoCompactThreshold(Number.POSITIVE_INFINITY), DEFAULT_THRESHOLD_PERCENT);
    assert.equal(clampAutoCompactThreshold(Number.NEGATIVE_INFINITY), DEFAULT_THRESHOLD_PERCENT);
  });
});

describe("normalizeAutoCompactPolicy", () => {
  it("fills in the default for a missing policy", () => {
    const policy = normalizeAutoCompactPolicy(null);
    assert.equal(policy.enabled, false);
    assert.equal(policy.thresholdPercent, DEFAULT_THRESHOLD_PERCENT);
  });

  it("keeps a well-formed policy", () => {
    const policy = normalizeAutoCompactPolicy({
      enabled: true,
      thresholdPercent: 60,
    });
    assert.equal(policy.enabled, true);
    assert.equal(policy.thresholdPercent, 60);
  });

  it("clamps an out-of-range threshold", () => {
    assert.equal(
      normalizeAutoCompactPolicy({ enabled: true, thresholdPercent: 200 }).thresholdPercent,
      MAX_THRESHOLD_PERCENT
    );
    assert.equal(
      normalizeAutoCompactPolicy({ enabled: true, thresholdPercent: 10 }).thresholdPercent,
      MIN_THRESHOLD_PERCENT
    );
  });

  it("only enables the setting for a literal true", () => {
    assert.equal(normalizeAutoCompactPolicy({ enabled: true }).enabled, true);
    assert.equal(normalizeAutoCompactPolicy({ enabled: false }).enabled, false);
    assert.equal(
      normalizeAutoCompactPolicy({ enabled: "yes" as unknown as boolean }).enabled,
      false
    );
    assert.equal(normalizeAutoCompactPolicy({}).enabled, false);
  });
});

describe("defaultAutoCompactPolicy", () => {
  it("is off with a threshold inside the range", () => {
    const policy = defaultAutoCompactPolicy();
    assert.equal(policy.enabled, false);
    assert.ok(
      policy.thresholdPercent >= MIN_THRESHOLD_PERCENT &&
        policy.thresholdPercent <= MAX_THRESHOLD_PERCENT
    );
  });
});

describe("autoCompactLabel", () => {
  it("reads Off when the setting is disabled", () => {
    assert.equal(autoCompactLabel({ enabled: false, thresholdPercent: 75 }), "Off");
  });

  it("shows the threshold when the setting is enabled", () => {
    assert.equal(autoCompactLabel({ enabled: true, thresholdPercent: 60 }), "On · 60%");
  });
});

describe("autoCompactDescription", () => {
  it("explains the off state", () => {
    const text = autoCompactDescription({ enabled: false, thresholdPercent: 75 });
    assert.match(text, /agent manages its own context/i);
  });

  it("names the threshold in the on state", () => {
    const text = autoCompactDescription({ enabled: true, thresholdPercent: 60 });
    assert.match(text, /60%/);
  });
});
