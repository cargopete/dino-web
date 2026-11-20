import assert from "node:assert/strict";
import { test } from "node:test";
import { quickQuestion, wantsResearch } from "./research.ts";

test("a report-shaped ask suggests research", () => {
  assert.ok(wantsResearch("Държавен служител ли е президентът? Разработи го като дипломен проект"));
  assert.ok(wantsResearch("Напиши доклад за Ботев"));
  assert.ok(wantsResearch("Помогни ми с курсовата по макроикономика"));
  assert.ok(wantsResearch("реферат за Възраждането"));
  assert.ok(wantsResearch("Напиши есе за любовта"));
  assert.ok(wantsResearch("Проучи кои са най-добрите градове за студенти"));
  assert.ok(wantsResearch("искам текст от 20 страници за климата"));
  assert.ok(wantsResearch("Презентация за паричната политика в три раздела"));
  assert.ok(wantsResearch("Write a report on the 2008 crisis"));
  assert.ok(wantsResearch("an essay on Hamlet"));
  assert.ok(wantsResearch("Help me outline my thesis"));
  assert.ok(wantsResearch("about 10 pages on solar power"));
  assert.ok(wantsResearch("Cover it in several sections"));
  assert.ok(wantsResearch("ДОКЛАД за Левски"));
});

test("a weak word counts only in a long ask", () => {
  assert.ok(!wantsResearch("сравни 2 и 3"));
  assert.ok(!wantsResearch("какъв е проектът"));
  assert.ok(
    wantsResearch(
      "Сравни централните банки на България, Румъния и Гърция по инструменти, независимост и реакция при последните кризи, с примери и данни",
    ),
  );
});

test("everyday words are not research", () => {
  assert.ok(!wantsResearch("колко градуса е навън"));
  assert.ok(!wantsResearch("What was reported yesterday?"));
  assert.ok(!wantsResearch("Кога идва есента?"));
  assert.ok(!wantsResearch("има курсови разлики в отчета"));
  assert.ok(!wantsResearch("page 3 please"));
});

test("a short plain question does not need research", () => {
  assert.ok(quickQuestion("колко градуса е"));
  assert.ok(quickQuestion("What is the capital of Peru?"));
  assert.ok(!quickQuestion(""));
  assert.ok(!quickQuestion("   "));
  assert.ok(!quickQuestion("Напиши доклад за Ботев"));
  assert.ok(!quickQuestion("сравни 2 и 3"));
  assert.ok(!quickQuestion("Обясни ми как работи инфлацията и защо централните банки вдигат лихвите"));
});
