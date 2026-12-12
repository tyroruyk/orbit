/**
 * Scroll decisions for the agent console.
 *
 * The rules live here rather than in the component so they can be tested
 * without a DOM: the console has to open a loaded transcript at its end, and
 * it has to leave the view alone while the user is reading back through it.
 */

/** How close to the bottom counts as "at the bottom", in pixels. */
export const NEAR_BOTTOM_THRESHOLD = 120;

/**
 * Whether a scroll container is close enough to its bottom to count as
 * "following the conversation".
 *
 * The console only scrolls itself when the user is already at the bottom. If
 * they have scrolled up to read something, a new chunk of text arriving must
 * not yank the view back down.
 */
export function isNearBottom(
  scrollHeight: number,
  scrollTop: number,
  clientHeight: number
): boolean {
  const distance = scrollHeight - scrollTop - clientHeight;
  return distance < NEAR_BOTTOM_THRESHOLD;
}

/**
 * The scroll position that puts the container at its very bottom.
 *
 * Returns 0 when the content is shorter than the container: a negative scroll
 * offset is not a thing, and the browser clamps it anyway.
 */
export function bottomScrollTop(scrollHeight: number, clientHeight: number): number {
  return Math.max(0, scrollHeight - clientHeight);
}
