import { useMemo, useRef, useState, type KeyboardEvent } from "react";
import { ChevronRight } from "lucide-react";
import { useT, type MessageKey } from "../../i18n/locale";
import { cn } from "../../lib/cn";
import { StatusChip } from "../../components/ui/status-chip";
import { statusTone } from "../status-tone";
import { depthOf, hierarchyOrder, type PlanTask, type PlanView } from "../plan";

/**
 * The accessible plan hierarchy (WAI-ARIA tree): goal, groups and tasks with
 * their status. It mirrors the graph for keyboard and screen-reader users.
 */
export function TaskTree({
  view,
  selected,
  onSelect,
}: {
  view: PlanView;
  selected: string | null;
  onSelect: (id: string) => void;
}) {
  const t = useT();
  const order = useMemo(() => hierarchyOrder(view), [view]);
  const parents = useMemo(
    () => new Set(view.tasks.map((x) => x.parent).filter(Boolean)),
    [view],
  );
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set());
  const [focused, setFocused] = useState<string | null>(null);
  const refs = useRef(new Map<string, HTMLLIElement>());
  const hidden = (task: PlanTask) => {
    let at = task.parent ? view.byId.get(task.parent) : undefined;
    while (at) {
      if (closed.has(at.id)) return true;
      at = at.parent ? view.byId.get(at.parent) : undefined;
    }
    return false;
  };
  const visible = order.filter((x) => !hidden(x));
  const current =
    (focused && visible.some((x) => x.id === focused) && focused) ||
    (selected && visible.some((x) => x.id === selected) && selected) ||
    visible[0]?.id;
  const move = (id: string | undefined) => {
    if (!id) return;
    setFocused(id);
    refs.current.get(id)?.focus();
  };
  const toggle = (id: string, open: boolean) =>
    setClosed((prev) => {
      const next = new Set(prev);
      if (open) next.delete(id);
      else next.add(id);
      return next;
    });
  const onKey = (e: KeyboardEvent<HTMLLIElement>, task: PlanTask) => {
    const at = visible.findIndex((x) => x.id === task.id);
    const group = parents.has(task.id);
    const open = group && !closed.has(task.id);
    const key = e.key;
    if (key === "ArrowDown") move(visible[at + 1]?.id);
    else if (key === "ArrowUp") move(visible[at - 1]?.id);
    else if (key === "Home") move(visible[0]?.id);
    else if (key === "End") move(visible.at(-1)?.id);
    else if (key === "ArrowRight") {
      if (group && !open) toggle(task.id, true);
      else if (open) move(visible[at + 1]?.id);
    } else if (key === "ArrowLeft") {
      if (open) toggle(task.id, false);
      else move(task.parent ?? undefined);
    } else if (key === "Enter" || key === " ") onSelect(task.id);
    else return;
    e.preventDefault();
  };
  return (
    <ul
      role="tree"
      aria-label={t("proj.tree")}
      className="grid grid-cols-[minmax(0,1fr)] gap-0.5"
    >
      {visible.map((task) => {
        const depth = depthOf(view, task.id);
        const group = parents.has(task.id);
        const open = group && !closed.has(task.id);
        return (
          <li
            key={task.id}
            ref={(el) => {
              if (el) refs.current.set(task.id, el);
              else refs.current.delete(task.id);
            }}
            role="treeitem"
            data-id={task.id}
            aria-level={depth + 1}
            aria-expanded={group ? open : undefined}
            aria-selected={selected === task.id}
            tabIndex={task.id === current ? 0 : -1}
            onKeyDown={(e) => onKey(e, task)}
            onFocus={() => setFocused(task.id)}
            onClick={() => onSelect(task.id)}
            className={cn(
              "flex min-w-0 cursor-pointer items-center gap-2 rounded-[10px] py-1.5 pe-2 text-sm outline-none focus-visible:ring-2 focus-visible:ring-focus",
              selected === task.id ? "bg-ink/5" : "hover:bg-ink/5",
            )}
            style={{ paddingInlineStart: `${0.5 + depth * 1.25}rem` }}
          >
            <span aria-hidden className="grid size-4 place-items-center">
              {group && (
                <ChevronRight
                  className={cn(
                    "size-3.5 text-subtle transition-transform duration-(--duration-fast)",
                    open && "rotate-90",
                  )}
                  onClick={(e) => {
                    e.stopPropagation();
                    toggle(task.id, !open);
                  }}
                />
              )}
            </span>
            <span className="min-w-0 flex-1 truncate">{task.title}</span>
            <span className="hidden shrink-0 text-xs text-muted sm:inline">
              {t(`kind.${task.kind}` as MessageKey)}
            </span>
            {task.kind !== "goal" && (
              <StatusChip
                className="shrink-0"
                tone={statusTone(task.status)}
                live={task.status === "running"}
              >
                {t(`status.${task.status}` as MessageKey)}
              </StatusChip>
            )}
          </li>
        );
      })}
    </ul>
  );
}
