import { usePanel, useSnapshot } from "../../app/panel";
import { ConnectionsPage } from "../connections/ConnectionsPage";

export default function ConnectionsRoute() {
  const { go, data } = usePanel();
  const snapshot = useSnapshot();
  return (
    <ConnectionsPage
      key={snapshot.project.id}
      snapshot={snapshot}
      onOpenTask={(task) => go("execution", task)}
      paging={data.paging}
      onLoadOlder={(resource, cursor) => void data.loadPage(resource, cursor)}
    />
  );
}
