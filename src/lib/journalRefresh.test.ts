import assert from "node:assert/strict";
import test from "node:test";
import { backlinksRefreshToken, calendarDraftAfterOpen, visibleJournalsAfterRefresh } from "./journalRefresh.ts";

test("обновление сохраняет число загруженных дней и добавляет новый день", () => {
  const current = ["2026_11_02", "2026_11_01", "2026_10_31", "2026_10_30", "2026_10_29", "2026_10_28", "2026_10_27"];
  const available = ["2026_11_03", ...current, "2026_10_26", "2026_10_25"];
  assert.deepEqual(visibleJournalsAfterRefresh(current, available, 5), [
    "2026_11_03",
    "2026_11_02",
    "2026_11_01",
    "2026_10_31",
    "2026_10_30",
    "2026_10_29",
    "2026_10_28",
    "2026_10_27",
  ]);
});

test("первая загрузка ограничена размером порции", () => {
  const available = ["2026_11_03", "2026_11_02", "2026_11_01", "2026_10_31", "2026_10_30", "2026_10_29"];
  assert.deepEqual(visibleJournalsAfterRefresh([], available, 5), available.slice(0, 5));
});

test("перезагрузка после сохранения включает выбранный старый день", () => {
  const days = ["2026_11_06", "2026_11_05", "2026_11_04", "2026_11_03"];
  assert.deepEqual(visibleJournalsAfterRefresh(days.slice(0, 2), days, 2, days[3]), days);
  assert.deepEqual(visibleJournalsAfterRefresh(days.slice(0, 2), days, 2, "2026_11_01"), days.slice(0, 2));
});

test("переход к другому дню закрывает пустой черновик", () => {
  assert.equal(calendarDraftAfterOpen("2026_11_03", "2026_11_04"), null);
  assert.equal(calendarDraftAfterOpen("2026_11_03", "2026_11_03"), "2026_11_03");
  assert.equal(calendarDraftAfterOpen("2026_11_03", "2026_11_04", "текст"), "2026_11_03");
  assert.equal(calendarDraftAfterOpen(null, "2026_11_04"), null);
});

test("backlinks_refresh_key_reloads", () => {
  assert.notEqual(backlinksRefreshToken("2026_11_03", 1), backlinksRefreshToken("2026_11_03", 2));
  assert.equal(backlinksRefreshToken("2026_11_03", 1), backlinksRefreshToken("2026_11_03", 1));
});
