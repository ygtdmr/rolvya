import { getRouteApi, useNavigate } from "@tanstack/react-router";
import { usePanel, useSnapshot } from "../../app/panel";
import { ResultsPage } from "../results/ResultsPage";

const route = getRouteApi("/p/$project/results-activity");

export default function ResultsRoute() {
  const { go, data } = usePanel();
  const snapshot = useSnapshot();
  const { task, kind } = route.useSearch();
  const navigate = useNavigate();
  const set = (patch: Record<string, string | undefined>) =>
    void navigate({
      to: ".",
      search: (prev: Record<string, unknown>) => ({ ...prev, ...patch }),
      replace: true,
    } as never);
  return (
    <ResultsPage
      key={snapshot.project.id}
      snapshot={snapshot}
      task={task ?? null}
      kind={kind ?? null}
      onTask={(next) => set({ task: next ?? undefined })}
      onKind={(next) => set({ kind: next ?? undefined })}
      onOpenTask={(id) => go("execution", id)}
      paging={data.paging}
      onLoadOlder={(resource, cursor) => void data.loadPage(resource, cursor)}
    />
  );
}
