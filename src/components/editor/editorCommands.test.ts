import test from "node:test";
import assert from "node:assert/strict";
import { classifyEditorKey, nextBlockStatus } from "./editorCommands.ts";

const statuses = [
  { marker: "LATER", visible: true },
  { marker: "TODO", visible: true },
  { marker: "DOING", visible: false },
  { marker: "DONE", visible: true },
];

test("обычный блок становится задачей в бэклоге", () => {
  assert.equal(nextBlockStatus(null, statuses), "LATER");
});

test("следующий статус берётся из модели блока, а не из черновика", () => {
  assert.equal(nextBlockStatus("LATER", statuses), "TODO");
});

test("скрытые статусы пропускаются, последний замыкает цикл", () => {
  assert.equal(nextBlockStatus("TODO", statuses), "DONE");
  assert.equal(nextBlockStatus("DONE", statuses), "LATER");
});

test("скрытый текущий статус ведёт к первому видимому", () => {
  assert.equal(nextBlockStatus("DOING", statuses), "LATER");
});

test("без настроенных видимых статусов используется стандартный порядок", () => {
  assert.equal(nextBlockStatus("LATER", []), "TODO");
  assert.equal(nextBlockStatus("CANCELED", []), "LATER");
});

test("Ctrl+Enter переключает статус, IME не вызывает команду", () => {
  const event = {
    key: "Enter", code: "Enter", ctrlKey: true, metaKey: false,
    altKey: false, shiftKey: false, isComposing: false, keyCode: 13,
  };
  const context = { value: "текст", selectionStart: 0, selectionEnd: 0 };
  assert.equal(classifyEditorKey(event, context), "cycleStatus");
  assert.equal(classifyEditorKey({ ...event, isComposing: true }, context), null);
});
