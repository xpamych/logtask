import assert from "node:assert/strict";
import test from "node:test";
import { clockLabel, clockMenuLeft } from "./clockOverview.ts";

const task = {
  uuid: "id",
  page: "2026_12_05",
  content: "Задача",
  startedAt: null,
  endedAt: null,
  total: null,
};

test("завершённая задача показывает сохранённую длительность", () => {
  assert.equal(clockLabel({ ...task, total: "12:03:04", endedAt: "2026-12-05 Sat 10:00:00" }, new Date(2026, 11, 5, 12)), "12:03:04");
  assert.equal(clockLabel(task, new Date()), "0:00:00");
});

test("активный CLOCK добавляет текущий интервал к прошлым записям", () => {
  const running = { ...task, total: "1:00:00", startedAt: "2026-12-05 Sat 10:30:15" };
  assert.equal(clockLabel(running, new Date(2026, 11, 5, 11, 0, 0)), "1:29:45");
  assert.equal(clockLabel({ ...running, total: null }, new Date(2026, 11, 5, 10, 30, 20)), "0:00:05");
});

test("активный CLOCK поддерживает формат Logseq без секунд", () => {
  assert.equal(clockLabel({ ...task, startedAt: "2026-12-05 Sat 10:30" }, new Date(2026, 11, 5, 10, 30, 30)), "0:00:30");
});

test("меню остаётся внутри горизонтальных границ окна", () => {
  assert.equal(clockMenuLeft(230, 480, 1280), 230);
  assert.equal(clockMenuLeft(230, 359, 375), 8);
  assert.equal(clockMenuLeft(900, 480, 1280), 792);
});

test("некорректная дата не создаёт NaN и сохраняет прошлую длительность", () => {
  assert.equal(clockLabel({ ...task, total: "0:10:00", startedAt: "не дата" }, new Date()), "0:10:00");
  assert.equal(clockLabel({ ...task, startedAt: "2026-02-30 Mon 10:00:00" }, new Date()), "0:00:00");
});
