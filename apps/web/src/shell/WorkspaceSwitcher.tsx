import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import {
  Building2,
  Check,
  ChevronsUpDown,
  Plus,
  Settings2,
} from "lucide-react";
import { useT, type MessageKey } from "../i18n/locale";
import { cn } from "../lib/cn";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "../components/ui/popover";
import { Button } from "../components/ui/button";
import { Field } from "../components/ui/field";
import { AppLink } from "../components/ui/link";
import { useExtras } from "../app/extras";
import { useAction } from "../app/use-action";
import { sideItem, sideLabel } from "./side-item";

/**
 * Workspaces and their projects. The controller does not provide workspaces
 * yet, so production shows the one current context and says so; the demo
 * build simulates switching and creating them (Part B proposal).
 */
export function WorkspaceSwitcher({ collapsed }: { collapsed: boolean }) {
  const t = useT();
  const x = useExtras();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const action = useAction();
  const current = x?.current();
  return (
    <Popover
      open={open}
      onOpenChange={(o) => {
        setOpen(o);
        if (!o) setCreating(false);
      }}
    >
      <PopoverTrigger
        className={cn(sideItem(collapsed), "h-12")}
        title={collapsed ? t("shell.workspace") : undefined}
      >
        <span
          aria-hidden
          className="grid size-8 shrink-0 place-items-center rounded-[10px] bg-tone-primary-soft text-tone-primary-text"
        >
          <Building2 className="size-4" />
        </span>
        <span className={cn(sideLabel(collapsed), "leading-tight")}>
          <span className="block text-xs text-muted">
            {t("shell.workspace")}
          </span>
          <span className="block truncate font-medium">
            {current?.name ?? t("shell.workspace.current")}
          </span>
        </span>
        {!collapsed && <ChevronsUpDown aria-hidden className="text-subtle" />}
      </PopoverTrigger>
      <PopoverContent side="right" align="start" className="w-80 text-sm">
        {!x ? (
          <>
            <p className="font-medium">{t("shell.workspace")}</p>
            <p className="mt-1 text-muted">{t("shell.workspace.note")}</p>
          </>
        ) : (
          <div className="grid gap-1">
            <p className="px-2 pt-1 pb-2 text-xs text-muted">
              {t("x.ws.yours")}
            </p>
            <ul className="grid gap-0.5">
              {x.workspaces().map((w) => (
                <li key={w.id}>
                  <button
                    type="button"
                    className="flex w-full items-center gap-3 rounded-control px-2 py-2 text-left hover:bg-ink/5"
                    onClick={() => {
                      x.switchWorkspace(w.id);
                      setOpen(false);
                      void navigate({ to: "/" });
                    }}
                  >
                    <span
                      aria-hidden
                      className="grid size-7 shrink-0 place-items-center rounded-[8px] bg-tone-primary-soft text-xs font-semibold text-tone-primary-text"
                    >
                      {w.name.slice(0, 1).toUpperCase()}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate font-medium">
                        {w.name}
                      </span>
                      <span className="block text-xs text-muted">
                        {t(`x.role.${w.role}` as MessageKey)} ·{" "}
                        {t("x.ws.projects", { n: w.projects })}
                      </span>
                    </span>
                    {w.id === current?.id && (
                      <Check aria-hidden className="size-4" />
                    )}
                  </button>
                </li>
              ))}
            </ul>
            <div className="my-1 h-px bg-line" />
            {creating ? (
              <form
                className="grid gap-2 p-1"
                onSubmit={async (e) => {
                  e.preventDefault();
                  const id = await action.run(() => x.createWorkspace(name));
                  if (id) {
                    setName("");
                    setCreating(false);
                    setOpen(false);
                    void navigate({ to: "/settings/workspace" });
                  }
                }}
              >
                <Field
                  label={t("x.ws.name")}
                  value={name}
                  autoFocus
                  error={action.error ? t(action.error as MessageKey) : null}
                  onChange={(e) => setName(e.target.value)}
                />
                <p className="text-xs text-muted">{t("x.ws.createNote")}</p>
                <Button
                  type="submit"
                  variant="primary"
                  size="sm"
                  loading={action.busy}
                >
                  {t("x.ws.create")}
                </Button>
              </form>
            ) : (
              <button
                type="button"
                className="flex items-center gap-2 rounded-control px-2 py-2 text-left hover:bg-ink/5"
                onClick={() => setCreating(true)}
              >
                <Plus aria-hidden className="size-4" />
                {t("x.ws.new")}
              </button>
            )}
            <AppLink
              to="/settings/workspace"
              onClick={() => setOpen(false)}
              className="flex items-center gap-2 rounded-control px-2 py-2 hover:bg-ink/5"
            >
              <Settings2 aria-hidden className="size-4" />
              {t("x.ws.settings")}
            </AppLink>
          </div>
        )}
      </PopoverContent>
    </Popover>
  );
}
