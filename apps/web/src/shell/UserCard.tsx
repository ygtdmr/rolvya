import { useSyncExternalStore } from "react";
import {
  LogOut,
  MonitorSmartphone,
  MoreHorizontal,
  UserRound,
} from "lucide-react";
import { humanSession } from "../auth/session";
import { useT, type MessageKey } from "../i18n/locale";
import { cn } from "../lib/cn";
import { useExtras } from "../app/extras";
import { usePanel } from "../app/panel";
import { Avatar } from "../components/ui/avatar";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "../components/ui/dropdown-menu";

/** Short, stable label for an opaque account id; never a secret. */
const short = (id: string) => `${id.slice(0, 4)}…${id.slice(-4)}`;

/** Who is signed in and their role in the current project. */
export function UserCard({
  collapsed,
  onAccount,
}: {
  collapsed: boolean;
  onAccount: () => void;
}) {
  const t = useT();
  const session = useSyncExternalStore(
    humanSession.subscribe,
    () => humanSession.getSnapshot().session,
  );
  const role = usePanel().data.snapshot?.role;
  const extras = useExtras();
  // The demo's simulated account has a display name; the controller gives an id.
  const name = extras
    ? extras.me().name
    : session
      ? short(session.user)
      : t("account.demoUser");
  const roleLabel = role
    ? t(`ws.role.${role}` as MessageKey)
    : t("shell.user.noRole");
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        aria-label={t("shell.user.menu")}
        className={cn(
          "flex w-full min-w-0 items-center gap-3 rounded-control p-2 text-left hover:bg-ink/5",
          collapsed && "justify-center",
        )}
      >
        <Avatar name={name} />
        <span
          className={collapsed ? "sr-only" : "min-w-0 flex-1 leading-tight"}
        >
          <span className="block truncate text-sm font-medium text-ink">
            {name}
          </span>
          <span className="block truncate text-xs text-muted">{roleLabel}</span>
        </span>
        {!collapsed && (
          <MoreHorizontal aria-hidden className="size-4 shrink-0 text-subtle" />
        )}
      </DropdownMenuTrigger>
      <DropdownMenuContent side="right" align="end">
        <DropdownMenuLabel>{t("account.signedIn")}</DropdownMenuLabel>
        <DropdownMenuItem onSelect={onAccount}>
          <UserRound aria-hidden />
          {t("account.title")}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => void humanSession.logout()}>
          <LogOut aria-hidden />
          {t("account.signOut")}
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => void humanSession.logout(true)}>
          <MonitorSmartphone aria-hidden />
          {t("account.signOutAll")}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
