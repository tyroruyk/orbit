import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  NEAR_BOTTOM_THRESHOLD,
  bottomScrollTop,
  isNearBottom,
} from "./agentScroll.ts";

describe("isNearBottom", () => {
  it("is true when the container is scrolled to the bottom", () => {
    assert.equal(isNearBottom(1000, 700, 300), true);
  });

  it("is true just above the bottom", () => {
    const scrollTop = 1000 - 300 - (NEAR_BOTTOM_THRESHOLD - 1);
    assert.equal(isNearBottom(1000, scrollTop, 300), true);
  });

  it("is false once the user has scrolled well up", () => {
    const scrollTop = 1000 - 300 - (NEAR_BOTTOM_THRESHOLD + 1);
    assert.equal(isNearBottom(1000, scrollTop, 300), false);
  });

  it("is true when the content fits in the container", () => {
    // Nothing to scroll, so there is no distance from the bottom.
    assert.equal(isNearBottom(200, 0, 300), true);
  });

  it("is false at the top of a long transcript", () => {
    assert.equal(isNearBottom(5000, 0, 300), false);
  });
});

describe("bottomScrollTop", () => {
  it("puts the container at the very bottom", () => {
    assert.equal(bottomScrollTop(1000, 300), 700);
  });

  it("is zero when the content is shorter than the container", () => {
    // A negative offset is not a position a browser will honour.
    assert.equal(bottomScrollTop(200, 300), 0);
  });

  it("is zero when the content exactly fills the container", () => {
    assert.equal(bottomScrollTop(300, 300), 0);
  });
});
