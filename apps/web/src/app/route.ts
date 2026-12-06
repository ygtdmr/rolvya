import { SECTIONS, isId, type Section } from "../api/model";
import type { AccountTab } from "../shell/Account";
export interface Route {
  section: Section;
  project: string | null;
  task: string | null;
  /** Personal account page, outside the project sections. */
  account?: AccountTab | null;
}
const TABS: AccountTab[] = ["profile", "security", "sessions", "display"];
export function parseRoute(hash: string): Route {
  const [path, query = ""] = hash.replace(/^#/, "").split("?");
  const [section, project] = (path ?? "").replace(/^\//, "").split("/");
  if (section === "account")
    return {
      section: "projects",
      project: null,
      task: null,
      account: TABS.includes(project as AccountTab)
        ? (project as AccountTab)
        : "profile",
    };
  const params = new URLSearchParams(query);
  const task = params.get("task");
  return {
    section: SECTIONS.includes(section as Section)
      ? (section as Section)
      : "projects",
    project: project && isId(project) ? project : null,
    task: task && isId(task) ? task : null,
    account: null,
  };
}
export function routeHash(route: Route): string {
  if (route.account) return `#/account/${route.account}`;
  return `#/${route.section}${route.project && isId(route.project) ? "/" + route.project : ""}${route.task && isId(route.task) ? "?task=" + encodeURIComponent(route.task) : ""}`;
}
