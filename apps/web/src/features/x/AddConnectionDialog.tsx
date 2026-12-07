import { useState } from "react";
import { useT, type MessageKey } from "../../i18n/locale";
import { Dialog, DialogContent } from "../../components/ui/dialog";
import { Button } from "../../components/ui/button";
import { Field } from "../../components/ui/field";
import { Notice } from "../../components/ui/notice";
import { Segmented } from "../../components/ui/segmented";
import { useExtras, type NewConnection } from "../../app/extras";
import { useAction } from "../../app/use-action";

const PROVIDERS: NewConnection["provider"][] = [
  "github",
  "anthropic",
  "openai",
  "aws",
];

/**
 * Records a provider consent for the workspace. The connection starts
 * unverified and is usable only after verification. Demo build only; real
 * provider flows (GitHub App install, API keys, AWS roles) come with the
 * live integrations.
 */
export function AddConnectionDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  const x = useExtras();
  const action = useAction();
  const [provider, setProvider] =
    useState<NewConnection["provider"]>("anthropic");
  const [label, setLabel] = useState("");
  const [account, setAccount] = useState("");
  if (!x) return null;
  return (
    <Dialog open={open} onOpenChange={(o) => !action.busy && onOpenChange(o)}>
      <DialogContent title={t("x.conn.title")} description={t("x.conn.d")}>
        <form
          className="grid gap-4"
          onSubmit={async (e) => {
            e.preventDefault();
            const done = await action.run(async () => {
              await x.addConnection({ provider, label, account });
              return true;
            });
            if (done) {
              setLabel("");
              setAccount("");
              onOpenChange(false);
            }
          }}
        >
          <div className="grid gap-1.5 text-sm">
            <span className="text-muted">{t("x.conn.provider")}</span>
            <Segmented
              label={t("x.conn.provider")}
              value={provider}
              onChange={setProvider}
              options={PROVIDERS.map((p) => ({
                value: p,
                label: t(`x.conn.p.${p}` as MessageKey),
              }))}
            />
          </div>
          <Field
            label={t("x.conn.label")}
            value={label}
            onChange={(e) => setLabel(e.target.value)}
          />
          <Field
            label={t("x.conn.account")}
            hint={t(`x.conn.hint.${provider}` as MessageKey)}
            value={account}
            onChange={(e) => setAccount(e.target.value)}
          />
          <Notice tone="info">{t("x.conn.secret")}</Notice>
          {action.error && (
            <Notice tone="fail" role="alert">
              {t(action.error as MessageKey)}
            </Notice>
          )}
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              onClick={() => onOpenChange(false)}
            >
              {t("ui.cancel")}
            </Button>
            <Button type="submit" variant="primary" loading={action.busy}>
              {t("x.conn.add")}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
