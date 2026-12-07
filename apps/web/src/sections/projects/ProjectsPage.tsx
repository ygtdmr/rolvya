import type { Snapshot } from "../../api/model";
import { useT, type MessageKey } from "../../i18n/locale";
import { PageHeader } from "../../components/ui/page-header";
import {
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "../../components/ui/tabs";
import { Overview } from "./Overview";
import { PlanTab } from "./PlanTab";

export type ProjectsTab = "overview" | "plan";

/** Projects section: overview first, the plan one tab away (spec A4). */
export function ProjectsPage(props: {
  snapshot: Snapshot;
  tab: ProjectsTab;
  onTab: (tab: ProjectsTab) => void;
  selected: string | null;
  onSelect: (id: string | null) => void;
  onOpenExecution: (id: string) => void;
}) {
  const t = useT();
  const { project, role, plan } = props.snapshot;
  return (
    <main>
      <PageHeader
        title={project.name}
        meta={t("proj.meta", {
          repo: project.repository ?? t("pm.noRepository"),
          role: t(`ws.role.${role}` as MessageKey),
          v: plan.version,
        })}
      />
      <Tabs
        value={props.tab}
        onValueChange={(v) => props.onTab(v as ProjectsTab)}
      >
        <TabsList aria-label={t("proj.tabs")}>
          <TabsTrigger value="plan">{t("proj.tab.plan")}</TabsTrigger>
          <TabsTrigger value="overview">{t("proj.tab.overview")}</TabsTrigger>
        </TabsList>
        <TabsContent value="overview">
          <Overview snapshot={props.snapshot} />
        </TabsContent>
        <TabsContent value="plan">
          <PlanTab
            key={project.id}
            snapshot={props.snapshot}
            selected={props.selected}
            onSelect={props.onSelect}
            onOpenExecution={props.onOpenExecution}
          />
        </TabsContent>
      </Tabs>
    </main>
  );
}
