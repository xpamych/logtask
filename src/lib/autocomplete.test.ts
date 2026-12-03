import assert from "node:assert/strict";
import test from "node:test";
import { AutocompleteController, type AutocompleteItem } from "./autocomplete.ts";

const ID = "019a2f10-7c3e-7c21-9f4a-3fd6c6e1a812";
const block = (uuid: string, text: string): AutocompleteItem => ({ id: uuid, text, page: "Журнал" });

function fixture(overrides: Record<string, unknown> = {}) {
  const accepted: { text: string; caret: number; sourceUuid?: string }[] = [];
  const errors: string[] = [];
  const controller = new AutocompleteController({
    searchPages: async () => ["Alpha", "Beta"],
    searchBlocks: async () => [block("one", "Первый"), block("two", "Второй")],
    createRef: async () => ({ ref: `((${ID}))`, uuid: "fresh" }),
    onAccept: (result) => accepted.push(result),
    onError: (error) => errors.push(error),
    debounceMs: 0,
    ...overrides,
  });
  return { controller, accepted, errors };
}

test("page autocomplete вставляет wiki-ссылку и управляет клавиатурой", async () => {
  const { controller, accepted } = fixture();
  await controller.onInput("[[Al", 4);
  assert.equal(controller.open, true);
  assert.deepEqual(controller.items.map((item) => item.text), ["Alpha", "Beta"]);
  assert.equal(controller.onKeyDown({ key: "ArrowDown", preventDefault() {} }), true);
  await controller.onKeyDown({ key: "Enter", preventDefault() {} });
  assert.deepEqual(accepted, [{ text: "[[Beta]]", caret: 8 }]);
  assert.equal(controller.open, false);
  assert.equal(controller.onKeyDown({ key: "Enter", preventDefault() {} }), false);
});

test("block autocomplete создаёт постоянный ref до вставки", async () => {
  const events: string[] = [];
  const { controller, accepted } = fixture({
    createRef: async (uuid: string) => {
      events.push(`create:${uuid}`);
      return { ref: `((${ID}))`, uuid: "fresh" };
    },
    onAccept: (result: { text: string; caret: number }) => {
      accepted.push(result);
      events.push("accept");
    },
  });
  await controller.onInput("((перв", 6);
  await controller.onKeyDown({ key: "Tab", preventDefault() {} });
  assert.deepEqual(events, ["create:one", "accept"]);
  assert.equal(accepted[0].text, `((${ID}))`);
});

test("block autocomplete возвращает новый UUID редактируемого блока", async () => {
  const { controller, accepted } = fixture({
    createRef: async () => ({ ref: `((${ID}))`, uuid: "fresh-target", sourceUuid: "fresh-source" }),
  });
  await controller.onInput("((перв", 6);
  await controller.accept(controller.items[0]);
  assert.equal(accepted[0].sourceUuid, "fresh-source");
});

test("пустой block query не вызывает IPC", async () => {
  let calls = 0;
  const { controller } = fixture({
    searchBlocks: async () => { calls++; return []; },
  });
  await controller.onInput("((", 2);
  assert.equal(calls, 0);
  assert.equal(controller.open, false);
});

test("устаревший ответ поиска не заменяет новый", async () => {
  let resolveOld!: (items: AutocompleteItem[]) => void;
  const { controller } = fixture({
    searchBlocks: (query: string) => query === "old"
      ? new Promise<AutocompleteItem[]>((resolve) => { resolveOld = resolve; })
      : Promise.resolve([block("new", "Новый")]),
  });
  const old = controller.onInput("((old", 5);
  const current = controller.onInput("((new", 5);
  resolveOld([block("old", "Старый")]);
  await Promise.all([old, current]);
  assert.deepEqual(controller.items.map((item) => item.id), ["new"]);
});

test("ошибка создания ref сохраняет draft и сообщает причину", async () => {
  const { controller, accepted, errors } = fixture({
    createRef: async () => { throw new Error("диск недоступен"); },
  });
  await controller.onInput("((перв", 6);
  await controller.accept(controller.items[0]);
  assert.equal(accepted.length, 0);
  assert.deepEqual(errors, ["диск недоступен"]);
});

test("Escape закрывает список, стрелки цикличны", async () => {
  const { controller } = fixture();
  await controller.onInput("[[A", 3);
  assert.equal(controller.onKeyDown({ key: "ArrowUp", preventDefault() {} }), true);
  assert.equal(controller.activeIndex, 1);
  assert.equal(controller.onKeyDown({ key: "ArrowDown", preventDefault() {} }), true);
  assert.equal(controller.activeIndex, 0);
  assert.equal(controller.onKeyDown({ key: "Escape", preventDefault() {} }), true);
  assert.equal(controller.open, false);
});

test("отложенное создание ref не перезаписывает новый текст", async () => {
  let resolveRef!: (value: { ref: string; uuid: string }) => void;
  const { controller, accepted } = fixture({
    createRef: () => new Promise<{ ref: string; uuid: string }>((resolve) => { resolveRef = resolve; }),
  });
  await controller.onInput("((old", 5);
  const accepting = controller.accept(controller.items[0]);
  await controller.onInput("new text", 8);
  resolveRef({ ref: `((${ID}))`, uuid: "fresh" });
  await accepting;
  assert.equal(accepted.length, 0);
});

test("повторный accept не запускает конкурирующее создание ref", async () => {
  let calls = 0;
  let resolveRef!: (value: { ref: string; uuid: string }) => void;
  const { controller, accepted } = fixture({
    createRef: () => {
      calls++;
      return new Promise<{ ref: string; uuid: string }>((resolve) => { resolveRef = resolve; });
    },
  });
  await controller.onInput("((old", 5);
  const first = controller.accept(controller.items[0]);
  const second = controller.accept(controller.items[0]);
  resolveRef({ ref: `((${ID}))`, uuid: "fresh" });
  await Promise.all([first, second]);
  assert.equal(calls, 1);
  assert.equal(accepted.length, 1);
});

test("ошибка поиска закрывает список и видна пользователю", async () => {
  const { controller, errors } = fixture({
    searchBlocks: async () => { throw new Error("поиск недоступен"); },
  });
  await controller.onInput("((old", 5);
  assert.equal(controller.open, false);
  assert.deepEqual(errors, ["поиск недоступен"]);
});
