import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { Menu, Search } from "lucide-react";
import type { Section } from "../api/model";
import { useT } from "../i18n/locale";
import { cn } from "../lib/cn";
import { TooltipProvider } from "../components/ui/tooltip";
import { Sheet, SheetContent, SheetTrigger } from "../components/ui/sheet";
import { Sidebar } from "./Sidebar";
// Loaded on first open: the palette (cmdk) and help are not needed to start.
const CommandPalette = lazy(() =>
  import("./CommandPalette").then((m) => ({ default: m.CommandPalette })),
);
const HelpDialog = lazy(() =>
  import("./HelpDialog").then((m) => ({ default: m.HelpDialog })),
);
import { MOBILE, useMedia } from "./use-media";
import lockupUrl from "../../../../assets/brand/rolvya-lockup.svg?url";
import lockupReversedUrl from "../../../../assets/brand/rolvya-lockup-reversed.svg?url";

const SIDEBAR_KEY = "rolvya.v3.sidebar";
const readCollapsed = () => {
  try {
    return localStorage.getItem(SIDEBAR_KEY) === "collapsed";
  } catch {
    return false;
  }
};

const typing = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  (target.isContentEditable ||
    ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));

/**
 * The root layout of every authenticated route: sidebar (a sheet below
 * 768px), the command palette, help, and the main region.
 */
export function AppShell({
  section,
  standalone,
  onProject,
  onAccount,
  children,
}: {
  section: Section | null;
  standalone: boolean;
  onProject: (project: string) => void;
  onAccount: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const mobile = useMedia(MOBILE);
  const [collapsed, setCollapsed] = useState(readCollapsed);
  const [sheet, setSheet] = useState(false);
  const [palette, setPalette] = useState(false);
  const [help, setHelp] = useState(false);

  const toggle = () =>
    setCollapsed((c) => {
      try {
        localStorage.setItem(SIDEBAR_KEY, c ? "expanded" : "collapsed");
      } catch {
        /* Layout preferences are optional. */
      }
      return !c;
    });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((open) => !open);
      } else if (
        e.key === "?" &&
        !e.metaKey &&
        !e.ctrlKey &&
        !e.altKey &&
        !typing(e.target)
      ) {
        e.preventDefault();
        setHelp(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const sidebar = (inSheet: boolean) => (
    <Sidebar
      collapsed={inSheet ? false : collapsed}
      section={section}
      standalone={standalone}
      {...(inSheet
        ? { onNavigate: () => setSheet(false) }
        : { onToggle: toggle })}
      onSearch={() => {
        setSheet(false);
        setPalette(true);
      }}
      onHelp={() => {
        setSheet(false);
        setHelp(true);
      }}
      onProject={(id) => {
        setSheet(false);
        onProject(id);
      }}
      onAccount={onAccount}
    />
  );

  return (
    <TooltipProvider delayDuration={300}>
      <a
        href="#main"
        onClick={(e) => {
          e.preventDefault();
          document.getElementById("main")?.focus();
        }}
        className="sr-only z-50 rounded-pill bg-active px-4 py-2 text-active-ink focus:not-sr-only focus:fixed focus:top-3 focus:left-3"
      >
        {t("shell.skip")}
      </a>
      <div className="min-h-dvh bg-page md:p-3">
        <div className="flex min-h-dvh flex-col bg-surface md:min-h-[calc(100dvh-1.5rem)] md:flex-row md:rounded-app">
          {mobile ? (
            <header className="sticky top-0 z-30 flex items-center gap-2 border-b border-line bg-surface/95 px-3 py-2 backdrop-blur">
              <Sheet open={sheet} onOpenChange={setSheet}>
                <SheetTrigger
                  aria-label={t("shell.menu")}
                  className="grid size-10 place-items-center rounded-pill text-ink hover:bg-ink/5"
                >
                  <Menu aria-hidden className="size-5" />
                </SheetTrigger>
                <SheetContent
                  title={t("shell.navigation")}
                  side="left"
                  className="w-[min(18rem,100vw)] p-0 pt-6"
                >
                  {sidebar(true)}
                </SheetContent>
              </Sheet>
              <img
                src={lockupUrl}
                alt="Rolvya"
                width={94}
                height={28}
                className="h-7 w-auto dark:hidden"
              />
              <img
                src={lockupReversedUrl}
                alt="Rolvya"
                width={94}
                height={28}
                className="hidden h-7 w-auto dark:block"
              />
              <button
                type="button"
                aria-label={t("shell.search")}
                onClick={() => setPalette(true)}
                className="ml-auto grid size-10 place-items-center rounded-pill text-ink hover:bg-ink/5"
              >
                <Search aria-hidden className="size-5" />
              </button>
            </header>
          ) : (
            <div
              className={cn(
                "sticky top-3 h-[calc(100dvh-1.5rem)] shrink-0 overflow-y-auto transition-[width] duration-(--duration-base) ease-(--ease-standard)",
                collapsed ? "w-[76px]" : "w-60",
              )}
            >
              {sidebar(false)}
            </div>
          )}
          <div
            id="main"
            tabIndex={-1}
            className="min-w-0 flex-1 p-4 outline-none md:p-8"
          >
            {children}
          </div>
        </div>
      </div>
      <Suspense>
        {palette && (
          <CommandPalette
            open
            onOpenChange={setPalette}
            onProject={onProject}
            onAccount={onAccount}
          />
        )}
        {help && <HelpDialog open onOpenChange={setHelp} />}
      </Suspense>
    </TooltipProvider>
  );
}
