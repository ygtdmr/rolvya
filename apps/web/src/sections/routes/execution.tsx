import { getRouteApi } from "@tanstack/react-router";
import { usePanel, useSnapshot } from "../../app/panel";
import { ExecutionPage } from "../execution/ExecutionPage";

const route = getRouteApi("/p/$project/execution");

export default function ExecutionRoute() {
  const { go, selectTask } = usePanel();
  const snapshot = useSnapshot();
  const { task } = route.useSearch();
  return (
    <ExecutionPage
      snapshot={snapshot}
      task={task ?? null}
      onTask={selectTask}
      onNavigate={(s) => go(s === "costs" ? "costs-approvals" : "projects")}
    />
  );
}
