import assert from "node:assert/strict";
import test from "node:test";
import { tokenRefConflictName } from "./integrationTokens.ts";

const sources = [
  { id: "gitea-alr", name: "git.alr-pkg.ru", tokenRef: "logtask" },
  { id: "gitea-lg", name: "git.linux-gaming.ru", tokenRef: "logtask-lg" },
  { id: "github", name: "GitHub", tokenRef: " logtask " },
];

test("находит другой источник с тем же именем токена", () => {
  assert.equal(tokenRefConflictName(sources, "gitea-alr", "logtask"), "GitHub");
});

test("пустое имя токена не конфликтует", () => {
  assert.equal(tokenRefConflictName(sources, "gitea-alr", null), null);
  assert.equal(tokenRefConflictName(sources, "gitea-alr", "   "), null);
});

test("собственное имя не считается конфликтом", () => {
  assert.equal(tokenRefConflictName(sources, "gitea-lg", "logtask-lg"), null);
});
