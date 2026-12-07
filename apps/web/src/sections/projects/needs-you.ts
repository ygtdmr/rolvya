import { CircleSlash, Gauge, PauseCircle, Radar, Scale } from "lucide-react";
import type { Snapshot } from "../../api/model";
import type { MessageKey } from "../../i18n/locale";
import type { NeedsYouItem } from "../../components/ui/needs-you";
import { sectionPath } from "../../app/route";

type Translate = (
  key: MessageKey,
  vars?: Record<string, string | number>,
) => string;

/**
 * What waits for a person in this project, most urgent kind first: budget
 * gate states, then blocked tasks, then attempts whose worker went silent.
 * Past budget approvals are history and never appear here.
 */
export function needsYou(
  snapshot: Snapshot,
  project: string,
  t: Translate,
): NeedsYouItem[] {
  const out: NeedsYouItem[] = [];
  const costs = sectionPath("costs-approvals", project);
  const finance = snapshot.finance;
  if (finance?.paused)
    out.push({
      id: "budget-paused",
      tone: "risk",
      icon: PauseCircle,
      title: t("proj.needs.paused"),
      detail: t("proj.needs.paused.d"),
      to: costs,
    });
  if (finance?.overCeiling)
    out.push({
      id: "budget-over",
      tone: "risk",
      icon: Gauge,
      title: t("proj.needs.over"),
      detail: t("proj.needs.over.d"),
      to: costs,
    });
  if (finance && finance.unknownLiabilities > 0)
    out.push({
      id: "budget-unknown",
      tone: "risk",
      icon: Scale,
      title: t("proj.needs.unknown", { n: finance.unknownLiabilities }),
      detail: t("proj.needs.unknown.d"),
      to: costs,
    });
  for (const task of snapshot.tasks)
    if (task.kind === "leaf" && task.status === "blocked")
      out.push({
        id: `blocked-${task.id}`,
        tone: "critical",
        icon: CircleSlash,
        title: t("proj.needs.blocked", { title: task.title }),
        detail: task.blockers[0] ?? t("proj.needs.blocked.d"),
        to: sectionPath("execution", project, task.id),
      });
  const titles = new Map(snapshot.tasks.map((x) => [x.id, x.title]));
  for (const attempt of snapshot.attempts)
    if (attempt.state === "unknown")
      out.push({
        id: `lost-${attempt.id}`,
        tone: "critical",
        icon: Radar,
        title: t("proj.needs.lost", { id: attempt.id }),
        detail: t("proj.needs.lost.d", {
          task: titles.get(attempt.task) ?? attempt.task,
        }),
        to: sectionPath("execution", project, attempt.task),
      });
  return out;
}

/** Items that come from the budget gate, for the highlight card. */
export const budgetItems = (items: NeedsYouItem[]) =>
  items.filter((i) => i.id.startsWith("budget-"));
