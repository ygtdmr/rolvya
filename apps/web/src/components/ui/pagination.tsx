import { ChevronLeft, ChevronRight } from "lucide-react";
import { useT } from "../../i18n/locale";
import { cn } from "../../lib/cn";
import { Button } from "./button";

/** Numbered pages with previous and next, like the reference table footer. */
export function Pagination({
  page,
  pages,
  onPage,
}: {
  page: number;
  pages: number;
  onPage: (page: number) => void;
}) {
  const t = useT();
  if (pages <= 1) return null;
  const shown = [...new Set([1, page - 1, page, page + 1, pages])]
    .filter((p) => p >= 1 && p <= pages)
    .sort((a, b) => a - b);
  return (
    <nav aria-label={t("ui.pagination")} className="flex items-center gap-1">
      <Button
        size="icon"
        aria-label={t("ui.previous")}
        disabledReason={page <= 1 ? t("ui.previous") : null}
        onClick={() => onPage(page - 1)}
      >
        <ChevronLeft aria-hidden />
      </Button>
      {shown.map((p) => (
        <button
          key={p}
          type="button"
          aria-label={t("ui.page", { n: p })}
          aria-current={p === page ? "page" : undefined}
          onClick={() => onPage(p)}
          className={cn(
            "grid size-9 place-items-center rounded-pill text-sm tabular",
            p === page
              ? "bg-active text-active-ink"
              : "text-ink hover:bg-ink/5",
          )}
        >
          {p}
        </button>
      ))}
      <Button
        size="icon"
        aria-label={t("ui.next")}
        disabledReason={page >= pages ? t("ui.next") : null}
        onClick={() => onPage(page + 1)}
      >
        <ChevronRight aria-hidden />
      </Button>
    </nav>
  );
}
