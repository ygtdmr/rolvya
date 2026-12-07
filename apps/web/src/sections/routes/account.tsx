import { getRouteApi } from "@tanstack/react-router";
import { usePreferences } from "../../app/preferences-context";
import { AccountPage, type AccountTab } from "../../shell/Account";

const route = getRouteApi("/account/$tab");

export default function AccountRoute() {
  const { tab } = route.useParams();
  const { preferences, setPreferences } = usePreferences();
  return (
    <AccountPage
      tab={tab as AccountTab}
      preferences={preferences}
      setPreferences={setPreferences}
    />
  );
}
