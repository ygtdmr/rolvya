import { usePanel, useSnapshot } from "../../app/panel";
import { CostsPage } from "../costs/CostsPage";

export default function CostsRoute() {
  const { data } = usePanel();
  const snapshot = useSnapshot();
  return (
    <CostsPage
      key={snapshot.project.id}
      snapshot={snapshot}
      active={data.availability === "live"}
      onRefresh={data.refresh}
      paging={data.paging}
      onLoadOlder={(cursor) => void data.loadPage("approvals", cursor)}
    />
  );
}
