import { getRouteApi, useNavigate } from "@tanstack/react-router";
import { usePanel, useSnapshot } from "../../app/panel";
import { ProjectsPage } from "../projects/ProjectsPage";

const route = getRouteApi("/p/$project/projects");

export default function ProjectsRoute() {
  const { go, selectTask } = usePanel();
  const snapshot = useSnapshot();
  const { tab, task } = route.useSearch();
  const navigate = useNavigate();
  return (
    <ProjectsPage
      snapshot={snapshot}
      // The plan is the primary tab and opens first.
      tab={tab ?? "plan"}
      onTab={(next) =>
        void navigate({
          to: ".",
          search: (prev: Record<string, unknown>) => ({
            ...prev,
            tab: next === "plan" ? undefined : next,
          }),
          replace: true,
        } as never)
      }
      selected={task ?? null}
      onSelect={selectTask}
      onOpenExecution={(id) => go("execution", id)}
    />
  );
}
