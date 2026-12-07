import { Dialog as D } from "radix-ui";
import { FolderGit2, Monitor, Moon, Sun, UserRound } from "lucide-react";
import { useT, type MessageKey } from "../i18n/locale";
import { usePanel } from "../app/panel";
import { usePreferences } from "../app/preferences-context";
import type { Preferences } from "../app/preferences";
import { overlayClass } from "../components/ui/dialog";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "../components/ui/command";
import { NAV } from "./nav-items";

const THEMES: { id: Preferences["theme"]; icon: typeof Sun }[] = [
  { id: "system", icon: Monitor },
  { id: "light", icon: Sun },
  { id: "dark", icon: Moon },
];

/** ⌘K: go to a section, switch project, open the account, set the theme. */
export function CommandPalette({
  open,
  onOpenChange,
  onProject,
  onAccount,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onProject: (project: string) => void;
  onAccount: () => void;
}) {
  const t = useT();
  const { go, data } = usePanel();
  const { preferences, setPreferences } = usePreferences();
  const run = (action: () => void) => () => {
    onOpenChange(false);
    action();
  };
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal>
        <D.Overlay className={overlayClass} />
        <D.Content
          aria-describedby={undefined}
          className="fixed top-[15vh] left-1/2 z-50 w-[min(36rem,calc(100vw-2rem))] -translate-x-1/2 overflow-hidden rounded-card border border-line bg-raised shadow-raised data-[state=open]:animate-[panel-pop-in_var(--duration-base)_var(--ease-standard)] data-[state=closed]:animate-[panel-pop-out_var(--duration-base)_var(--ease-standard)]"
        >
          <D.Title className="sr-only">{t("shell.cmd.title")}</D.Title>
          <Command label={t("shell.cmd.title")} loop>
            <CommandInput placeholder={t("shell.search.placeholder")} />
            <CommandList>
              <CommandEmpty>{t("shell.search.empty")}</CommandEmpty>
              <CommandGroup heading={t("shell.cmd.sections")}>
                {NAV.map(({ id, key, icon: Icon }) => (
                  <CommandItem
                    key={id}
                    value={t(key)}
                    onSelect={run(() => go(id))}
                  >
                    <Icon aria-hidden />
                    {t(key)}
                  </CommandItem>
                ))}
              </CommandGroup>
              {data.projects.length > 1 && (
                <CommandGroup heading={t("shell.cmd.projects")}>
                  {data.projects.map((p) => (
                    <CommandItem
                      key={p.id}
                      value={`${p.name} ${p.id}`}
                      onSelect={run(() => onProject(p.id))}
                    >
                      <FolderGit2 aria-hidden />
                      {p.name}
                    </CommandItem>
                  ))}
                </CommandGroup>
              )}
              <CommandGroup heading={t("shell.cmd.other")}>
                <CommandItem
                  value={t("account.title")}
                  onSelect={run(onAccount)}
                >
                  <UserRound aria-hidden />
                  {t("account.title")}
                </CommandItem>
                {THEMES.map(({ id, icon: Icon }) => {
                  const label = t("shell.cmd.theme", {
                    theme: t(`settings.theme.${id}` as MessageKey),
                  });
                  return (
                    <CommandItem
                      key={id}
                      value={label}
                      onSelect={run(() =>
                        setPreferences({ ...preferences, theme: id }),
                      )}
                    >
                      <Icon aria-hidden />
                      {label}
                    </CommandItem>
                  );
                })}
              </CommandGroup>
            </CommandList>
          </Command>
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
