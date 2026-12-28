import { useState } from "react";
import { Check, ChevronsUpDown, FolderGit2, Plus } from "lucide-react";
import { useExtras } from "../app/extras";
import {
  CreateProjectDialog,
  useCreatesProjects,
} from "../features/create-project";
import { NewProjectDialog } from "../features/x/NewProjectDialog";
import { useT } from "../i18n/locale";
import { cn } from "../lib/cn";
import { usePanel } from "../app/panel";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "../components/ui/popover";
import {
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from "../components/ui/command";
import { sideItem, sideLabel } from "./side-item";

/** The authorized projects, with search; choosing one keeps the section. */
export function ProjectSwitcher({
  collapsed,
  onProject,
}: {
  collapsed: boolean;
  onProject: (project: string) => void;
}) {
  const t = useT();
  const { data, project } = usePanel();
  const [open, setOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const x = useExtras();
  const creates = useCreatesProjects();
  const current = data.projects.find((p) => p.id === project);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        className={cn(sideItem(collapsed), "h-12")}
        aria-label={`${t("ws.switch")}: ${current?.name ?? t("ws.choose")}`}
      >
        <span
          aria-hidden
          className="grid size-8 shrink-0 place-items-center rounded-[10px] bg-ink/5 text-muted"
        >
          <FolderGit2 className="size-4" />
        </span>
        <span className={cn(sideLabel(collapsed), "leading-tight")}>
          <span className="block text-xs text-muted">{t("ws.project")}</span>
          <span className="block truncate font-medium">
            {current?.name ?? t("ws.choose")}
          </span>
        </span>
        {!collapsed && <ChevronsUpDown aria-hidden className="text-subtle" />}
      </PopoverTrigger>
      <PopoverContent side="right" align="start" className="w-80 p-0">
        <Command label={t("ws.switch")}>
          <CommandInput placeholder={t("ws.find")} />
          <CommandList>
            <CommandEmpty>{t("ws.none")}</CommandEmpty>
            {data.projects.map((p) => (
              <CommandItem
                key={p.id}
                value={`${p.name} ${p.id}`}
                onSelect={() => {
                  setOpen(false);
                  onProject(p.id);
                }}
              >
                <span className="min-w-0 flex-1">
                  <span className="block truncate">{p.name}</span>
                  <span className="block truncate text-xs text-muted">
                    {p.detail}
                  </span>
                </span>
                {p.id === project && <Check aria-hidden />}
              </CommandItem>
            ))}
          </CommandList>
        </Command>
        {(x || creates) && (
          <div className="border-t border-line p-1.5">
            <button
              type="button"
              className="flex w-full items-center gap-2 rounded-control px-2.5 py-2 text-left text-sm hover:bg-ink/5"
              onClick={() => {
                setOpen(false);
                setCreating(true);
              }}
            >
              <Plus aria-hidden className="size-4" />
              {t("x.np.open")}
            </button>
          </div>
        )}
      </PopoverContent>
      {x ? (
        <NewProjectDialog
          open={creating}
          onOpenChange={setCreating}
          onCreated={(id) => setTimeout(() => onProject(id), 300)}
        />
      ) : (
        <CreateProjectDialog
          open={creating}
          onOpenChange={setCreating}
          onCreated={onProject}
        />
      )}
    </Popover>
  );
}
