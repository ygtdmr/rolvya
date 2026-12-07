import { useState } from "react";
import { Search } from "lucide-react";
import { useT, type MessageKey } from "../../i18n/locale";
import { cn } from "../../lib/cn";
import { StatusChip } from "../../components/ui/status-chip";
import { Pagination } from "../../components/ui/pagination";
import { Table, Td, Th, Tr, TwoLine } from "../../components/ui/table";
import { statusTone } from "../status-tone";
import type { TaskRow } from "./attempt-points";

const PAGE = 20;

/** Searchable, paged task table; a row opens the task sheet. */
export function TaskTable({
  rows,
  selected,
  onSelect,
}: {
  rows: TaskRow[];
  selected: string | null;
  onSelect: (id: string) => void;
}) {
  const t = useT();
  const [filter, setFilter] = useState("");
  const [page, setPage] = useState(1);
  const needle = filter.trim().toLowerCase();
  const matching = needle
    ? rows.filter((r) => `${r.title} ${r.id}`.toLowerCase().includes(needle))
    : rows;
  const pages = Math.max(1, Math.ceil(matching.length / PAGE));
  const current = Math.min(page, pages);
  const shown = matching.slice((current - 1) * PAGE, current * PAGE);
  return (
    <div className="grid grid-cols-1 gap-4">
      <label className="relative block w-full max-w-xs">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-subtle"
        />
        <input
          type="search"
          aria-label={t("exec.search")}
          placeholder={t("exec.search")}
          value={filter}
          onChange={(e) => {
            setFilter(e.target.value);
            setPage(1);
          }}
          className="h-10 w-full rounded-pill border border-line bg-raised ps-9 pe-4 text-sm outline-none focus:border-focus"
        />
      </label>
      <Table>
        <thead>
          <tr>
            <Th>{t("exec.col.task")}</Th>
            <Th>{t("exec.col.status")}</Th>
            <Th>{t("exec.col.model")}</Th>
            <Th numeric>{t("exec.col.attempts")}</Th>
            <Th>{t("exec.col.issue")}</Th>
          </tr>
        </thead>
        <tbody>
          {shown.map((r) => (
            <Tr
              key={r.id}
              interactive
              aria-selected={selected === r.id || undefined}
              className={cn(selected === r.id && "bg-raised")}
              onClick={() => onSelect(r.id)}
            >
              <Td className="max-w-80">
                <button
                  type="button"
                  className="block w-full text-left outline-none focus-visible:underline"
                  onClick={(e) => {
                    e.stopPropagation();
                    onSelect(r.id);
                  }}
                >
                  <TwoLine
                    primary={r.title}
                    secondary={
                      <>
                        <code className="font-mono">{r.id}</code> ·{" "}
                        {t(`kind.${r.kind}` as MessageKey)}
                      </>
                    }
                  />
                </button>
              </Td>
              <Td>
                <StatusChip
                  tone={statusTone(r.status)}
                  live={r.status === "running"}
                >
                  {t(`status.${r.status}` as MessageKey)}
                </StatusChip>
              </Td>
              <Td className="text-muted">
                {[r.model, r.effort].filter(Boolean).join(" · ") || "—"}
              </Td>
              <Td numeric>{r.attempts}</Td>
              <Td className="max-w-72 truncate text-muted">{r.issue ?? "—"}</Td>
            </Tr>
          ))}
        </tbody>
      </Table>
      {!matching.length && (
        <p className="text-sm text-muted">{t("exec.none")}</p>
      )}
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm text-muted">
        <span>
          {t("exec.showing", { n: shown.length, total: rows.length })}
        </span>
        <Pagination page={current} pages={pages} onPage={setPage} />
      </div>
    </div>
  );
}
