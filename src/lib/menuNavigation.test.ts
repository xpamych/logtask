import assert from "node:assert/strict";
import test from "node:test";
import { menuFocusIndex } from "./menuNavigation.ts";

test("стрелки в меню циклично перемещают фокус", () => {
  assert.equal(menuFocusIndex("ArrowDown", -1, 2), 0);
  assert.equal(menuFocusIndex("ArrowDown", 1, 2), 0);
  assert.equal(menuFocusIndex("ArrowUp", 0, 2), 1);
});

test("Home и End выбирают крайние команды меню", () => {
  assert.equal(menuFocusIndex("Home", 1, 3), 0);
  assert.equal(menuFocusIndex("End", 0, 3), 2);
  assert.equal(menuFocusIndex("Tab", 0, 3), null);
});
