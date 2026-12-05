import assert from "node:assert/strict";
import test from "node:test";
import { pushRecentPage } from "./recentPages.ts";

test("сохранённая страница поднимается в начало без дубликата", () => {
  assert.deepEqual(pushRecentPage(["a", "b", "c"], "b"), ["b", "a", "c"]);
});

test("недавние сохраняют десять последних страниц", () => {
  const pages = Array.from({ length: 10 }, (_, index) => `page-${index}`);
  assert.deepEqual(pushRecentPage(pages, "new"), ["new", ...pages.slice(0, 9)]);
});
