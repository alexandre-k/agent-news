// The few bun:test matchers these tests use, on node:test, which CI runs.
import assert from "node:assert/strict";
export { test } from "node:test";

export function expect(actual) {
  return {
    toBe: (want) => assert.strictEqual(actual, want),
    toEqual: (want) => assert.deepStrictEqual(actual, want),
    toBeTruthy: () => assert.ok(actual),
    toBeUndefined: () => assert.strictEqual(actual, undefined),
    toBeLessThan: (n) => assert.ok(actual < n, `${actual} < ${n}`),
    toBeLessThanOrEqual: (n) => assert.ok(actual <= n, `${actual} <= ${n}`),
  };
}
