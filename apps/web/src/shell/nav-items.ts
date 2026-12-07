import {
  FolderKanban,
  Network,
  Plug,
  ScrollText,
  Wallet,
  type LucideIcon,
} from "lucide-react";
import type { Section } from "../api/model";
import type { MessageKey } from "../i18n/locale";

/** The five sections (ADR 0042), in sidebar order. */
export const NAV: { id: Section; key: MessageKey; icon: LucideIcon }[] = [
  { id: "projects", key: "nav.projects", icon: FolderKanban },
  { id: "execution", key: "nav.execution", icon: Network },
  { id: "costs-approvals", key: "nav.costs", icon: Wallet },
  { id: "connections", key: "nav.connections", icon: Plug },
  { id: "results-activity", key: "nav.results", icon: ScrollText },
];
