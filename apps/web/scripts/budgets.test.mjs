import { test } from "node:test";
import assert from "node:assert/strict";
import { checkBudgets } from "./budgets.mjs";
const report = (entry, css, chunks = {}) => ({
  entryGzipBytes: entry,
  stylesheetGzipBytes: css,
  chunkGzipBytes: chunks,
});
test("within budget passes", () =>
  assert.deepEqual(
    checkBudgets(report(200 << 10, 50 << 10, { a: 100 << 10 })),
    [],
  ));
test("entry plus stylesheet over 300 KiB gzip fails", () =>
  assert.match(checkBudgets(report(260 << 10, 41 << 10)).join(), /initial/));
test("a chunk over 200 KiB gzip fails", () =>
  assert.match(
    checkBudgets(report(10, 10, { "chunk-x.js": (200 << 10) + 1 })).join(),
    /chunk-x\.js/,
  ));
