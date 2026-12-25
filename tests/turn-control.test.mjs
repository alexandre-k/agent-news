import { test, expect } from "./expect.mjs";
import { TurnControl, applyPendingSteering } from "../node_modules/page-side-agent/src/runtime/turn-control.js";

test("a queued message can be cancelled until the agent reads it", () => {
  const c = new TurnControl();
  const a = c.steer("only European sources");
  const b = c.steer("and in French");
  expect(a && b).toBeTruthy();
  expect(c.withdraw(a)).toBe(true);
  expect(c.withdraw(a)).toBe(false);
  const read = [];
  expect(applyPendingSteering(c, (t) => read.push(t))).toBe(1);
  expect(read).toEqual(["and in French"]);
  expect(c.isPending(b)).toBe(false);
  expect(c.withdraw(b)).toBe(false); // already part of the turn
});

test("nothing is queued once the turn is closed", () => {
  const c = new TurnControl();
  c.close();
  expect(c.steer("late")).toBe(false);
});
