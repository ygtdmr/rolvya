import { Fragment, type ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import { useT } from "../../i18n/locale";
import { AppLink } from "./link";

/** Page title row: breadcrumb, very large title, status, meta and actions. */
export function PageHeader({
  title,
  breadcrumb,
  status,
  meta,
  actions,
}: {
  title: string;
  breadcrumb?: { label: string; to?: string }[];
  status?: ReactNode;
  meta?: string;
  actions?: ReactNode;
}) {
  const t = useT();
  return (
    <header className="motion-rise mb-6 flex flex-wrap items-end justify-between gap-4">
      <div className="min-w-0">
        {breadcrumb && breadcrumb.length > 0 && (
          <nav aria-label={t("ui.breadcrumb")} className="mb-2">
            <ol className="flex items-center gap-1.5 text-sm text-muted">
              {breadcrumb.map((b, i) => (
                <Fragment key={`${b.label}-${i}`}>
                  {i > 0 && (
                    <ChevronRight
                      aria-hidden
                      className="size-3.5 text-subtle"
                    />
                  )}
                  <li className={i === breadcrumb.length - 1 ? "text-ink" : ""}>
                    {b.to ? (
                      <AppLink to={b.to} className="hover:text-ink">
                        {b.label}
                      </AppLink>
                    ) : (
                      <span aria-current="page">{b.label}</span>
                    )}
                  </li>
                </Fragment>
              ))}
            </ol>
          </nav>
        )}
        <div className="flex flex-wrap items-center gap-3">
          <h1
            data-page-heading
            tabIndex={-1}
            className="truncate text-title font-normal text-ink outline-none"
          >
            {title}
          </h1>
          {status}
        </div>
        {meta && <p className="mt-2 text-sm text-muted">{meta}</p>}
      </div>
      {actions && (
        <div className="flex flex-wrap items-center gap-2">{actions}</div>
      )}
    </header>
  );
}
