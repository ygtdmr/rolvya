import { useState } from "react";
import { useT, type MessageKey } from "../../i18n/locale";
import { Dialog, DialogContent } from "../../components/ui/dialog";
import { Button } from "../../components/ui/button";
import { Field } from "../../components/ui/field";
import { Notice } from "../../components/ui/notice";
import { Segmented } from "../../components/ui/segmented";
import { useExtras } from "../../app/extras";
import { useAction } from "../../app/use-action";

export const textareaClass =
  "min-h-24 w-full resize-y rounded-control border border-line bg-raised px-4 py-3 text-base text-ink transition-colors duration-(--duration-fast) placeholder:text-subtle";

/**
 * Journey 1: create a project with a goal, a remote repository, the access
 * mode, worker capacity and an authorized cost ceiling. It starts as a
 * non-executing draft until a plan is activated. Demo build only.
 */
export function NewProjectDialog({
  open,
  onOpenChange,
  onCreated,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (project: string) => void;
}) {
  const t = useT();
  const x = useExtras();
  const action = useAction();
  const [name, setName] = useState("");
  const [goal, setGoal] = useState("");
  const [repository, setRepository] = useState("");
  const [ceiling, setCeiling] = useState("50.00");
  const [mode, setMode] = useState<"api" | "cli">("api");
  const [capacity, setCapacity] = useState("4");
  if (!x) return null;
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (!action.busy) onOpenChange(o);
      }}
    >
      <DialogContent
        title={t("x.np.title")}
        description={t("x.np.d")}
        className="w-[min(36rem,calc(100vw-2rem))]"
      >
        <form
          className="grid gap-4"
          onSubmit={async (e) => {
            e.preventDefault();
            const id = await action.run(() =>
              x.createProject({
                name,
                goal,
                repository,
                ceiling,
                mode,
                capacity: Number(capacity) || 1,
              }),
            );
            if (id) {
              onOpenChange(false);
              setName("");
              setGoal("");
              setRepository("");
              onCreated(id);
            }
          }}
        >
          <Field
            label={t("x.np.name")}
            value={name}
            required
            onChange={(e) => setName(e.target.value)}
          />
          <label className="grid gap-1.5 text-sm">
            <span className="text-muted">{t("x.np.goal")}</span>
            <textarea
              className={textareaClass}
              value={goal}
              maxLength={1024}
              placeholder={t("x.np.goalHint")}
              onChange={(e) => setGoal(e.target.value)}
            />
          </label>
          <Field
            label={t("x.np.repo")}
            hint={t("x.np.repoHint")}
            value={repository}
            required
            onChange={(e) => setRepository(e.target.value)}
          />
          <div className="grid gap-4 sm:grid-cols-2">
            <Field
              label={t("x.np.ceiling")}
              hint={t("x.np.ceilingHint")}
              inputMode="decimal"
              value={ceiling}
              onChange={(e) => setCeiling(e.target.value)}
            />
            <Field
              label={t("x.np.capacity")}
              hint={t("x.np.capacityHint")}
              inputMode="numeric"
              value={capacity}
              onChange={(e) => setCapacity(e.target.value)}
            />
          </div>
          <div className="grid gap-1.5 text-sm">
            <span className="text-muted">{t("x.np.mode")}</span>
            <Segmented
              label={t("x.np.mode")}
              value={mode}
              onChange={setMode}
              options={[
                { value: "api", label: t("x.np.api") },
                { value: "cli", label: t("x.np.cli") },
              ]}
            />
          </div>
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
              {t("x.np.create")}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
