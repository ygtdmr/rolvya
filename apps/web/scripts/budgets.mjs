// ADR 0051 size budgets, measured on the audited production distribution.
export const INITIAL_GZIP_BUDGET = 300 << 10;
export const CHUNK_GZIP_BUDGET = 200 << 10;
/** Returns one message per exceeded budget; empty when within budget. */
export function checkBudgets(report) {
  const problems = [];
  const initial = report.entryGzipBytes + report.stylesheetGzipBytes;
  if (initial > INITIAL_GZIP_BUDGET)
    problems.push(
      `initial entry + stylesheet ${initial} B gzip > ${INITIAL_GZIP_BUDGET}`,
    );
  for (const [chunk, bytes] of Object.entries(report.chunkGzipBytes))
    if (bytes > CHUNK_GZIP_BUDGET)
      problems.push(`${chunk} ${bytes} B gzip > ${CHUNK_GZIP_BUDGET}`);
  return problems;
}
