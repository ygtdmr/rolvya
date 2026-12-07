import { Bell } from "lucide-react";
import { useFormat, useT } from "../i18n/locale";
import { cn } from "../lib/cn";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "../components/ui/popover";
import { useExtras } from "../app/extras";
import { toneFill, toneText } from "../components/ui/tone";
import { sideItem, sideLabel } from "./side-item";

const TONE = {
  info: "primary",
  risk: "risk",
  critical: "critical",
  ok: "ok",
} as const;

/**
 * Production has no notification feed yet, so there is no count and no badge.
 * The demo build lists the simulated controller's notices.
 */
export function NotificationsButton({ collapsed }: { collapsed: boolean }) {
  const t = useT();
  const f = useFormat();
  const x = useExtras();
  const items = x?.notifications() ?? [];
  const unread = items.filter((n) => !n.read).length;
  return (
    <Popover>
      <PopoverTrigger
        className={sideItem(collapsed)}
        aria-label={
          unread
            ? `${t("shell.notifications")}, ${t("x.ntf.unread", { n: unread })}`
            : undefined
        }
      >
        <span className="relative">
          <Bell aria-hidden />
          {unread > 0 && (
            <span
              aria-hidden
              className="motion-pop absolute -top-1.5 -right-1.5 grid min-w-4 place-items-center rounded-pill bg-tone-critical-soft px-1 text-[10px] leading-4 font-semibold text-tone-critical-text ring-2 ring-surface"
            >
              {unread > 9 ? "9+" : unread}
            </span>
          )}
        </span>
        <span className={sideLabel(collapsed)}>{t("shell.notifications")}</span>
      </PopoverTrigger>
      <PopoverContent side="right" align="end" className="w-96 p-0 text-sm">
        {!x ? (
          <div className="p-3">
            <p className="font-medium">{t("shell.notifications")}</p>
            <p className="mt-1 text-muted">{t("shell.notifications.note")}</p>
          </div>
        ) : (
          <>
            <div className="flex items-center justify-between border-b border-line px-4 py-3">
              <p className="font-medium">{t("shell.notifications")}</p>
              {unread > 0 && (
                <button
                  type="button"
                  className="text-xs font-medium text-tone-primary-text hover:underline"
                  onClick={() => x.markRead()}
                >
                  {t("x.ntf.readAll")}
                </button>
              )}
            </div>
            {items.length === 0 ? (
              <p className="px-4 py-6 text-center text-muted">
                {t("x.ntf.empty")}
              </p>
            ) : (
              <ul data-stagger className="max-h-96 overflow-y-auto py-1">
                {items.slice(0, 30).map((n) => (
                  <li key={n.id}>
                    <button
                      type="button"
                      onClick={() => x.markRead(n.id)}
                      className={cn(
                        "flex w-full gap-3 px-4 py-2.5 text-left hover:bg-ink/5",
                        n.read && "opacity-70",
                      )}
                    >
                      <span
                        aria-hidden
                        className={cn(
                          "mt-1.5 size-2 shrink-0 rounded-full",
                          toneFill[TONE[n.tone]],
                          toneText[TONE[n.tone]],
                          !n.read && "motion-pulse",
                        )}
                      />
                      <span className="min-w-0 flex-1">
                        <span className="block font-medium">{n.title}</span>
                        <span className="block text-muted">{n.detail}</span>
                        <span className="mt-0.5 block text-xs text-muted">
                          {f.date(n.at)}
                        </span>
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </>
        )}
      </PopoverContent>
    </Popover>
  );
}
