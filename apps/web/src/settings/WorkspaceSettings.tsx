import { useId, useState } from "react";
import {
  Building2,
  Crown,
  MailPlus,
  ShieldCheck,
  Trash2,
  Users,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { PageHeader } from "../components/ui/page-header";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../components/ui/card";
import { EmptyState } from "../components/ui/empty-state";
import { Button } from "../components/ui/button";
import { Field } from "../components/ui/field";
import { Notice } from "../components/ui/notice";
import { StatusChip } from "../components/ui/status-chip";
import { Table, Td, Th, Tr, TwoLine } from "../components/ui/table";
import { Dialog, DialogContent } from "../components/ui/dialog";
import { Select, type SelectOption } from "../components/ui/select";
import { useExtras, type Extras, type WorkspaceRole } from "../app/extras";
import { useAction } from "../app/use-action";

const CARDS: { key: MessageKey; icon: LucideIcon }[] = [
  { key: "ws.card.general", icon: Building2 },
  { key: "ws.card.members", icon: Users },
  { key: "ws.card.invitations", icon: MailPlus },
];

/**
 * Workspace settings. The controller has no workspaces yet: production shows
 * one honest placeholder per card. The demo build simulates the Part B model:
 * one admin per workspace, members, invitations, and admin elevation to
 * project Owner with step-up, audit and Owner notice.
 */
export function WorkspaceSettings() {
  const t = useT();
  const x = useExtras();
  if (!x)
    return (
      <main data-stagger className="grid grid-cols-1 gap-4">
        <PageHeader title={t("ws.page")} meta={t("ws.settings.pending")} />
        <div data-stagger className="grid grid-cols-1 gap-4 lg:grid-cols-3">
          {CARDS.map((c) => (
            <PlaceholderCard key={c.key} title={t(c.key)} icon={c.icon} />
          ))}
        </div>
      </main>
    );
  const ws = x.current();
  const admin = ws.role === "admin";
  return (
    <main data-stagger className="grid grid-cols-1 gap-4">
      <PageHeader
        title={ws.name}
        breadcrumb={[{ label: t("ws.page") }]}
        status={
          <StatusChip tone={admin ? "primary" : "neutral"}>
            {t(`x.role.${ws.role}` as MessageKey)}
          </StatusChip>
        }
        meta={t("x.ws.meta", {
          members: ws.members.length,
          projects: ws.projects,
        })}
      />
      {!admin && <Notice tone="info">{t("x.ws.memberNote")}</Notice>}
      <div
        data-stagger
        className="grid grid-cols-1 gap-4 xl:grid-cols-[2fr_1fr]"
      >
        <Members x={x} />
        <General x={x} />
      </div>
      <div data-stagger className="grid grid-cols-1 gap-4 xl:grid-cols-2">
        <Invitations x={x} />
        <Ownership x={x} />
      </div>
      <Audit x={x} />
    </main>
  );
}

function useRoleOptions(): SelectOption<WorkspaceRole>[] {
  const t = useT();
  return [
    { value: "member", label: t("x.role.member"), hint: t("x.role.member.d") },
    { value: "admin", label: t("x.role.admin"), hint: t("x.role.admin.d") },
  ];
}

function General({ x }: { x: Extras }) {
  const t = useT();
  const f = useFormat();
  const id = useId();
  const ws = x.current();
  const [name, setName] = useState(ws.name);
  const action = useAction();
  const admin = ws.role === "admin";
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{t("ws.card.general")}</CardTitle>
          <CardDescription>{t("x.ws.generalD")}</CardDescription>
        </div>
      </CardHeader>
      <form
        className="grid gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          void action.run(() => x.renameWorkspace(ws.id, name));
        }}
      >
        <Field
          label={t("x.ws.name")}
          value={name}
          disabled={!admin}
          error={action.error ? t(action.error as MessageKey) : null}
          onChange={(e) => setName(e.target.value)}
        />
        <dl className="grid grid-cols-2 gap-2 text-sm">
          <dt className="text-muted">{t("x.ws.admin")}</dt>
          <dd>{ws.members.find((m) => m.role === "admin")?.name}</dd>
          <dt className="text-muted">{t("x.ws.since")}</dt>
          <dd>{f.date(ws.members.find((m) => m.me)?.since ?? 0)}</dd>
        </dl>
        {admin && (
          <Button
            type="submit"
            variant="primary"
            size="sm"
            className="w-fit"
            loading={action.busy}
            disabled={name.trim() === ws.name}
          >
            {t("x.save")}
          </Button>
        )}
      </form>
    </Card>
  );
}

function Members({ x }: { x: Extras }) {
  const t = useT();
  const roleOptions = useRoleOptions();
  const id = useId();
  const ws = x.current();
  const admin = ws.role === "admin";
  const action = useAction();
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{t("ws.card.members")}</CardTitle>
          <CardDescription>{t("x.ws.membersD")}</CardDescription>
        </div>
      </CardHeader>
      {action.error && (
        <Notice tone="fail" role="alert" className="mb-3">
          {t(action.error as MessageKey)}
        </Notice>
      )}
      <Table label={t("ws.card.members")}>
        <thead>
          <tr>
            <Th>{t("x.ws.person")}</Th>
            <Th>{t("x.ws.role")}</Th>
            <Th className="text-right">
              <span className="sr-only">{t("x.actions")}</span>
            </Th>
          </tr>
        </thead>
        <tbody>
          {ws.members.map((m) => (
            <Tr key={m.id}>
              <Td>
                <TwoLine
                  primary={m.me ? `${m.name} (${t("x.you")})` : m.name}
                  secondary={m.email}
                />
              </Td>
              <Td>
                <Select
                  label={t("x.ws.roleOf", { name: m.name })}
                  value={m.role}
                  disabled={
                    !admin || action.busy || (m.me && m.role === "admin")
                  }
                  options={roleOptions}
                  onChange={(role) =>
                    void action.run(() => x.setMemberRole(ws.id, m.id, role))
                  }
                />
              </Td>
              <Td className="text-right">
                {admin && !m.me && (
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={t("x.ws.remove", { name: m.name })}
                    onClick={() =>
                      void action.run(() => x.removeMember(ws.id, m.id))
                    }
                  >
                    <Trash2 aria-hidden className="size-4" />
                  </Button>
                )}
              </Td>
            </Tr>
          ))}
        </tbody>
      </Table>
      <p className="mt-3 text-xs text-muted">{t("x.ws.oneAdmin")}</p>
    </Card>
  );
}

function Invitations({ x }: { x: Extras }) {
  const t = useT();
  const roleOptions = useRoleOptions();
  const f = useFormat();
  const id = useId();
  const ws = x.current();
  const admin = ws.role === "admin";
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<WorkspaceRole>("member");
  const action = useAction();
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{t("ws.card.invitations")}</CardTitle>
          <CardDescription>{t("x.ws.invitesD")}</CardDescription>
        </div>
      </CardHeader>
      {admin && (
        <form
          className="mb-4 grid gap-2 sm:grid-cols-[1fr_auto_auto] sm:items-start"
          onSubmit={async (e) => {
            e.preventDefault();
            const done = await action.run(async () => {
              await x.invite(ws.id, email, role);
              return true;
            });
            if (done) setEmail("");
          }}
        >
          <Field
            label={t("x.ws.email")}
            type="email"
            value={email}
            error={action.error ? t(action.error as MessageKey) : null}
            onChange={(e) => setEmail(e.target.value)}
          />
          <Select
            label={t("x.ws.role")}
            className="h-14"
            value={role}
            options={roleOptions}
            onChange={setRole}
          />
          <Button
            type="submit"
            variant="primary"
            className="h-14"
            loading={action.busy}
          >
            <MailPlus aria-hidden className="size-4" />
            {t("x.ws.invite")}
          </Button>
        </form>
      )}
      {ws.invitations.length === 0 ? (
        <EmptyState icon={MailPlus} title={t("x.ws.noInvites")} />
      ) : (
        <ul className="divide-y divide-line">
          {ws.invitations.map((i) => (
            <li
              key={i.id}
              className="flex items-center justify-between gap-3 py-2.5 text-sm"
            >
              <span className="min-w-0">
                <span className="block truncate font-medium">{i.email}</span>
                <span className="block text-xs text-muted">
                  {t(`x.role.${i.role}` as MessageKey)} · {f.date(i.at)}
                </span>
              </span>
              {admin && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() =>
                    void action.run(() => x.revokeInvitation(ws.id, i.id))
                  }
                >
                  {t("x.ws.revoke")}
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
}

function Ownership({ x }: { x: Extras }) {
  const t = useT();
  const id = useId();
  const ws = x.current();
  const admin = ws.role === "admin";
  const [target, setTarget] = useState<{ id: string; name: string } | null>(
    null,
  );
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{t("x.own.title")}</CardTitle>
          <CardDescription>{t("x.own.d")}</CardDescription>
        </div>
      </CardHeader>
      <ul className="divide-y divide-line">
        {ws.projectList.map((p) => {
          const mine = x.projectMembers(p.id).find((m) => m.me);
          return (
            <li
              key={p.id}
              className="flex items-center justify-between gap-3 py-2.5 text-sm"
            >
              <span className="min-w-0">
                <span className="block truncate font-medium">{p.name}</span>
                <span className="block text-xs text-muted">
                  {t("x.own.yourRole")}:{" "}
                  {mine ? t(`ws.role.${mine.role}` as MessageKey) : "—"}
                </span>
              </span>
              {admin && mine?.role !== "owner" && (
                <Button
                  size="sm"
                  onClick={() => setTarget({ id: p.id, name: p.name })}
                >
                  <Crown aria-hidden className="size-4" />
                  {t("x.own.become")}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
      {target && (
        <ElevateDialog x={x} project={target} onClose={() => setTarget(null)} />
      )}
    </Card>
  );
}

function ElevateDialog({
  x,
  project,
  onClose,
}: {
  x: Extras;
  project: { id: string; name: string };
  onClose: () => void;
}) {
  const t = useT();
  const action = useAction();
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const totp = x.me().totp;
  const owners = x.projectMembers(project.id).filter((m) => m.role === "owner");
  return (
    <Dialog open onOpenChange={(o) => !o && !action.busy && onClose()}>
      <DialogContent
        title={t("x.own.dialog", { project: project.name })}
        description={t("x.own.dialogD")}
      >
        <form
          className="grid gap-4"
          onSubmit={async (e) => {
            e.preventDefault();
            const done = await action.run(async () => {
              await x.elevateToOwner(project.id, password, code);
              return true;
            });
            if (done) onClose();
          }}
        >
          <Notice tone="wait" title={t("x.own.notice")}>
            {t("x.own.notified", {
              names: owners.map((o) => o.name).join(", ") || "—",
            })}
          </Notice>
          <Field
            label={t("x.own.password")}
            reveal
            autoComplete="current-password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
          {totp && (
            <Field
              label={t("x.own.code")}
              inputMode="numeric"
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          )}
          {action.error && (
            <Notice tone="fail" role="alert">
              {t(action.error as MessageKey)}
            </Notice>
          )}
          <div className="flex justify-end gap-2">
            <Button type="button" variant="ghost" onClick={onClose}>
              {t("ui.cancel")}
            </Button>
            <Button type="submit" variant="primary" loading={action.busy}>
              <ShieldCheck aria-hidden className="size-4" />
              {t("x.own.confirm")}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Audit({ x }: { x: Extras }) {
  const t = useT();
  const f = useFormat();
  const id = useId();
  const ws = x.current();
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{t("x.audit.title")}</CardTitle>
          <CardDescription>{t("x.audit.d")}</CardDescription>
        </div>
      </CardHeader>
      <ol data-stagger className="grid gap-2 text-sm">
        {ws.audit.slice(0, 20).map((a) => (
          <li
            key={a.id}
            className="flex items-baseline justify-between gap-4 border-b border-line pb-2 last:border-0"
          >
            <span>
              <span className="font-medium">{a.actor}</span>{" "}
              <span className="text-muted">· {a.title}</span>
            </span>
            <span className="shrink-0 text-xs text-muted">{f.date(a.at)}</span>
          </li>
        ))}
      </ol>
    </Card>
  );
}

function PlaceholderCard(props: { title: string; icon: LucideIcon }) {
  const t = useT();
  const id = useId();
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <CardTitle id={id}>{props.title}</CardTitle>
      </CardHeader>
      <EmptyState icon={props.icon} title={t("ws.notProvided")} />
    </Card>
  );
}
