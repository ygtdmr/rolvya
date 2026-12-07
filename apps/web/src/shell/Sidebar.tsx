import {
  CircleHelp,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
} from "lucide-react";
import type { Section } from "../api/model";
import { useT } from "../i18n/locale";
import { cn } from "../lib/cn";
import { usePanel } from "../app/panel";
import { usePreferences } from "../app/preferences-context";
import { sectionPath } from "../app/route";
import { AppLink } from "../components/ui/link";
import { Separator } from "../components/ui/separator";
import { NAV } from "./nav-items";
import { sideItem, sideLabel } from "./side-item";
import { WorkspaceSwitcher } from "./WorkspaceSwitcher";
import { ProjectSwitcher } from "./ProjectSwitcher";
import { NotificationsButton } from "./NotificationsButton";
import { SettingsMenu } from "./Settings";
import { UserCard } from "./UserCard";
// The approved marks (assets/brand), served as separate files. Expanded: the
// horizontal lockup, reversed in the dark theme. Collapsed: the light app-icon
// tile (Owner approval, spec Q1, 2026-12-07).
import lockupUrl from "../../../../assets/brand/rolvya-lockup.svg?url";
import lockupReversedUrl from "../../../../assets/brand/rolvya-lockup-reversed.svg?url";
import appIconUrl from "../../../../assets/brand/rolvya-app-icon.svg?url";

const isMac = () => /Mac|iPhone|iPad/.test(navigator.platform);

export function Sidebar({
  collapsed,
  section,
  standalone,
  onToggle,
  onNavigate,
  onSearch,
  onHelp,
  onProject,
  onAccount,
}: {
  collapsed: boolean;
  section: Section | null;
  standalone: boolean;
  /** Absent in the mobile sheet, which has no collapsed state. */
  onToggle?: () => void;
  /** Called after any navigation, so the mobile sheet can close. */
  onNavigate?: () => void;
  onSearch: () => void;
  onHelp: () => void;
  onProject: (project: string) => void;
  onAccount: () => void;
}) {
  const t = useT();
  const { project } = usePanel();
  const { preferences, setPreferences } = usePreferences();
  const home = project ? sectionPath("projects", project) : "/";
  const Toggle = collapsed ? PanelLeftOpen : PanelLeftClose;
  return (
    <div className="flex h-full flex-col gap-1 p-3">
      <div
        className={cn(
          "mb-2 flex items-center gap-2 px-1 pt-1",
          collapsed ? "flex-col" : "justify-between",
        )}
      >
        <AppLink to={home} onClick={onNavigate} className="rounded-control">
          {collapsed ? (
            <img
              src={appIconUrl}
              alt="Rolvya"
              width={36}
              height={36}
              className="size-9 rounded-[10px]"
            />
          ) : (
            <>
              <img
                src={lockupUrl}
                alt="Rolvya"
                width={107}
                height={32}
                className="h-8 w-auto dark:hidden"
              />
              <img
                src={lockupReversedUrl}
                alt="Rolvya"
                width={107}
                height={32}
                className="hidden h-8 w-auto dark:block"
              />
            </>
          )}
        </AppLink>
        {onToggle && (
          <button
            type="button"
            onClick={onToggle}
            aria-label={t(
              collapsed ? "shell.sidebar.expand" : "shell.sidebar.collapse",
            )}
            title={t(
              collapsed ? "shell.sidebar.expand" : "shell.sidebar.collapse",
            )}
            className="grid size-8 place-items-center rounded-pill text-muted hover:bg-ink/5 hover:text-ink"
          >
            <Toggle aria-hidden className="size-4.5" />
          </button>
        )}
      </div>
      <WorkspaceSwitcher collapsed={collapsed} />
      <ProjectSwitcher collapsed={collapsed} onProject={onProject} />
      <button
        type="button"
        onClick={onSearch}
        aria-keyshortcuts={isMac() ? "Meta+K" : "Control+K"}
        className={cn(
          sideItem(collapsed),
          "my-2 border border-line bg-raised text-muted hover:bg-raised hover:text-ink",
        )}
      >
        <Search aria-hidden />
        <span className={sideLabel(collapsed)}>{t("shell.search")}</span>
        {!collapsed && (
          <kbd
            aria-hidden
            className="rounded-[6px] border border-line px-1.5 font-mono text-[11px]"
          >
            {isMac() ? "⌘K" : "Ctrl K"}
          </kbd>
        )}
      </button>
      <nav aria-label={t("nav.sections")}>
        <ul className="grid gap-0.5">
          {NAV.map(({ id, key, icon: Icon }) => {
            const active = !standalone && section === id;
            return (
              <li key={id}>
                <AppLink
                  to={project ? sectionPath(id, project) : "/"}
                  aria-current={active ? "page" : undefined}
                  title={collapsed ? t(key) : undefined}
                  onClick={onNavigate}
                  className={sideItem(collapsed, active)}
                >
                  <Icon aria-hidden />
                  <span className={sideLabel(collapsed)}>{t(key)}</span>
                </AppLink>
              </li>
            );
          })}
        </ul>
      </nav>
      <div className="mt-auto grid gap-0.5 pt-4">
        <Separator className="mb-2" />
        <NotificationsButton collapsed={collapsed} />
        <SettingsMenu
          collapsed={collapsed}
          preferences={preferences}
          setPreferences={setPreferences}
        />
        <button
          type="button"
          onClick={onHelp}
          aria-keyshortcuts="Shift+?"
          className={sideItem(collapsed)}
        >
          <CircleHelp aria-hidden />
          <span className={sideLabel(collapsed)}>{t("shell.help")}</span>
        </button>
        <Separator className="my-2" />
        <UserCard
          collapsed={collapsed}
          onAccount={() => {
            onNavigate?.();
            onAccount();
          }}
        />
      </div>
    </div>
  );
}
