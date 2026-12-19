import assert from "node:assert/strict";
import { test } from "node:test";
import { createFrontendTestServer } from "./frontend-test-server.mjs";

const vite = await createFrontendTestServer();

const { addVocabularySuggestion, findBookmarks, findVocabularyConflicts, formatBookmarkList, formatBookmarkTime, formatTimestamp, formatTranscriptQuote, formatTranscriptQuotes, makeVocabularySuggestion, parseTimestampToMs } = await vite.ssrLoadModule("/src/lib/format.ts");
const { findSummaryMatches, getMarkdownHeadings, getMarkdownSection, getSummaryChecklist, parseInlineTokens, parseMarkdownBlocks, toggleSavedSummaryTask } = await vite.ssrLoadModule("/src/lib/markdown.ts");

test("accepts player timestamps and standalone timestamps copied from a quote", () => {
  for (const [text, expected] of [
    ["00:00", 0],
    ["  [01:23]  ", 83_000],
    ["(01:02:03)", 3_723_000],
    ["59:59", 3_599_000],
    ["120:00", 7_200_000],
    ["123:59:59", 446_399_000],
  ]) {
    assert.equal(parseTimestampToMs(text), expected, text);
  }

  for (const ms of [0, 7_000, 3_599_000, 3_600_000, 91_100_000]) {
    assert.equal(parseTimestampToMs(formatTimestamp(ms)), ms);
  }
});

test("pastes millisecond timestamps from bookmarks without losing precision", () => {
  for (const ms of [0, 5, 987, 1000, 1234, 3_600_005, 43_092_001]) {
    assert.equal(parseTimestampToMs(formatBookmarkTime(ms)), ms);
  }
  assert.equal(parseTimestampToMs("[01:23.4]"), 83_400);
  assert.equal(parseTimestampToMs("(01:23.45)"), 83_450);
  assert.equal(parseTimestampToMs("01:02:03.005"), 3_723_005);
  for (const invalid of ["00:60.005", "01:60:00.1", "00:00.", "00:00.0001", "00:00.-5", "00:00.5e1"]) {
    assert.equal(parseTimestampToMs(invalid), null, invalid);
  }
});

test("rejects malformed or unsafe timestamps instead of seeking", () => {
  for (const text of [
    "", ":05", "1e1:00", "-01:20", "00:60", "00:60:00", "01:00:60",
    "[01:23", "01:23)", "[01:23)", "[01:23] speaker: quote", "01: 23",
    "999999999999999999:00",
  ]) {
    assert.equal(parseTimestampToMs(text), null, text);
  }
});

test("copies only bookmark timestamps and one line per optional label", () => {
  assert.equal(formatBookmarkList([
    { positionMs: 1, label: null },
    { positionMs: 1234, label: "решение [Rust] *важно*" },
    { positionMs: 3_784_005, label: "вопрос\r\nответ" },
  ]), "00:00.001\n00:01.234 — решение [Rust] *важно*\n01:03:04.005 — вопрос ответ");
  assert.equal(formatBookmarkList([]), "");
});

test("finds bookmarks by the visible timecode or normalized label without reordering", () => {
  const bookmarks = [
    { positionMs: 2005, label: "Решение" },
    { positionMs: 5543212, label: null },
    { positionMs: 5600000, label: "Résumé" },
  ];
  assert.deepEqual(findBookmarks(bookmarks, "  РЕШЕНИЕ "), [bookmarks[0]]);
  assert.deepEqual(findBookmarks(bookmarks, "01:32:23.212"), [bookmarks[1]]);
  assert.deepEqual(findBookmarks(bookmarks, "RE\u0301SUME\u0301"), [bookmarks[2]]);
  assert.deepEqual(findBookmarks(bookmarks, "01:32"), [bookmarks[1]]);
  assert.equal(findBookmarks(bookmarks, " "), bookmarks);
});

test("formats only the supplied transcript quotes in order with time and speaker", () => {
  const segments = [
    { startMs: 1250, speakerId: 2, text: "ClickHouse\nсохраняет регистр" },
    { startMs: 3_723_000, speakerId: 1, text: "Rust хорошо подходит" },
  ];
  assert.equal(formatTranscriptQuote(segments[0], "Яна"), "[00:01] Яна: ClickHouse\nсохраняет регистр");
  assert.equal(formatTranscriptQuotes(segments, (id) => id === 2 ? "Яна" : "спикер 1"),
    "[00:01] Яна: ClickHouse\nсохраняет регистр\n\n[01:02:03] спикер 1: Rust хорошо подходит");
  assert.equal(formatTranscriptQuotes([], () => "unused"), "");
});

test("adds a vocabulary suggestion without overwriting existing draft text", () => {
  const suggestion = makeVocabularySuggestion("ClickHouse", "кликхаус");
  assert.deepEqual(suggestion, { canonical: "ClickHouse", aliases: ["кликхаус"] });
  const draft = "# комментарий\r\nClickHouse | кликхауз  \r\nRust";
  const added = addVocabularySuggestion(draft, suggestion);
  assert.equal(added.text, "# комментарий\r\nClickHouse | кликхауз, кликхаус  \r\nRust");
  assert.equal(addVocabularySuggestion(added.text, suggestion).status, "present");
  assert.deepEqual(addVocabularySuggestion("другое | КЛИКХАУС", suggestion), { status: "conflict", text: "другое | КЛИКХАУС" });
  assert.equal(makeVocabularySuggestion("hi|bye", "hi"), null);
  assert.deepEqual(makeVocabularySuggestion("Rust", "RUST"), { canonical: "Rust", aliases: [] });
  assert.deepEqual(makeVocabularySuggestion("Rust", "x,y"), { canonical: "Rust", aliases: [] });
});

test("warns only when an exact normalized vocabulary variant has several owners", () => {
  assert.deepEqual(findVocabularyConflicts([
    { canonical: "Первый", aliases: ["réseau", "Rust", "общий"] },
    { canonical: "ПЕРВЫЙ", aliases: ["общий", "RÉSEAU"] },
    { canonical: "Второй", aliases: ["re\u0301seau", "другой"] },
    { canonical: "Rust", aliases: ["раст"] },
  ]), [
    { term: "réseau", canonicals: ["Первый", "Второй"] },
    { term: "Rust", canonicals: ["Первый", "Rust"] },
  ]);
  assert.deepEqual(findVocabularyConflicts([
    { canonical: "Rust", aliases: ["раст", "Раст"] },
    { canonical: "ClickHouse", aliases: ["кликхаус"] },
  ]), []);
});

test("turns valid summary timestamps into seek tokens", () => {
  assert.deepEqual(parseInlineTokens("решение [01:23] и итог [01:02:03]"), [
    { kind: "text", text: "решение " },
    { kind: "timestamp", label: "01:23", ms: 83_000 },
    { kind: "text", text: " и итог " },
    { kind: "timestamp", label: "01:02:03", ms: 3_723_000 },
  ]);
});

test("lists saved summary headings by block index without collapsing duplicate titles", () => {
  const markdown = "# план [01:23]\n\nтекст\n\n### `Rust`\n\n# план [01:23]\n\n```\n# не заголовок\n```";
  assert.deepEqual(getMarkdownHeadings(parseMarkdownBlocks(markdown)), [
    { index: 0, level: 1, title: "план 01:23" },
    { index: 2, level: 3, title: "Rust" },
    { index: 3, level: 1, title: "план 01:23" },
  ]);
});

test("searches visible summary text by block, not across unrelated list items", () => {
  const markdown = "# Решение [01:23]\n\n- первый **Rust**\n- второй rust\n\n> Résumé\n\n---";
  const blocks = parseMarkdownBlocks(markdown);
  assert.deepEqual(findSummaryMatches(blocks, "  ruST  "), [1]);
  assert.deepEqual(findSummaryMatches(blocks, "первый Rust второй"), []);
  assert.deepEqual(findSummaryMatches(blocks, "RE\u0301SUME\u0301"), [2]);
  assert.deepEqual(findSummaryMatches(blocks, "решение 01:23"), [0]);
  assert.deepEqual(findSummaryMatches(blocks, " "), []);
});

test("copies the raw Markdown range of a heading, keeping nested and fenced content", () => {
  const markdown = "вступление\r\n\r\n## Решения\r\n**Rust** [01:23]\r\n### Детали\r\n```\r\n## не секция\r\n```\r\n\r\n## Решения\r\n- финал";
  const blocks = parseMarkdownBlocks(markdown);
  const headings = getMarkdownHeadings(blocks);
  assert.equal(getMarkdownSection(markdown, blocks, headings[0].index),
    "## Решения\n**Rust** [01:23]\n### Детали\n```\n## не секция\n```\n");
  assert.equal(getMarkdownSection(markdown, blocks, headings[2].index), "## Решения\n- финал");
  assert.equal(getMarkdownSection(markdown, blocks, 0), null);
  const openFence = "# Секция\n```text\n# не заголовок";
  assert.equal(getMarkdownSection(openFence, parseMarkdownBlocks(openFence), 0), openFence);
});

test("toggles one saved checklist marker without touching duplicates, fences, or line endings", () => {
  const markdown = "- [ ] проверить\r\n*\t[X]\tпроверить\r\n````md\r\n```\r\n- [ ] пример\r\n````\r\n";
  const blocks = parseMarkdownBlocks(markdown);
  assert.deepEqual(blocks[0].tasks, [
    { sourceLine: 0, checked: false },
    { sourceLine: 1, checked: true },
  ]);
  assert.equal(blocks[1].kind, "code");
  assert.deepEqual(findSummaryMatches(blocks, "[x]"), []);
  assert.equal(toggleSavedSummaryTask(markdown, { sourceLine: 1, checked: true }), markdown.replace("*\t[X]", "*\t[ ]"));
  assert.equal(toggleSavedSummaryTask(markdown, { sourceLine: 1, checked: false }), null);
  assert.equal(toggleSavedSummaryTask(markdown, { sourceLine: 4, checked: false }), null);
});

test("copies only open tasks in document order without surrounding meeting notes", () => {
  const markdown = "# Встреча\r\n\r\n  - [ ] **Позвонить** [01:23]\r\n- [x] закрытая\r\n- обычный пункт\r\n\r\n```\r\n- [ ] пример\r\n```\r\n\r\n* [ ] проверить";
  assert.deepEqual(getSummaryChecklist(markdown, parseMarkdownBlocks(markdown)), {
    total: 3, remaining: 2, markdown: "- [ ] **Позвонить** [01:23]\n* [ ] проверить",
  });
  const done = "- [X] готово";
  assert.deepEqual(getSummaryChecklist(done, parseMarkdownBlocks(done)), {
    total: 1, remaining: 0, markdown: "",
  });
});

test("keeps invalid and code-formatted timestamps as text", () => {
  assert.deepEqual(parseInlineTokens("[12:60] `[01:23]`"), [
    { kind: "text", text: "[12:60]" },
    { kind: "text", text: " " },
    { kind: "code", text: "[01:23]" },
  ]);
  assert.deepEqual(parseMarkdownBlocks("```text\r\n[01:23]\r\n```"), [
    { kind: "code", lang: "text", text: "[01:23]" },
  ]);
});
