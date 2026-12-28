import { useState, useSyncExternalStore } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { BudgetFailure } from "../api/budget";
import { humanSession } from "../auth/session";
import { Button } from "../components/ui/button";
import { Dialog, DialogContent } from "../components/ui/dialog";
import { Field } from "../components/ui/field";
import { Notice } from "../components/ui/notice";
import { projectsKey } from "../data/query";
import { useT, type MessageKey } from "../i18n/locale";

/** Whether this account may create projects; the controller decides again. */
export function useCreatesProjects(): boolean {
  return useSyncExternalStore(
    humanSession.subscribe,
    () => humanSession.getSnapshot().session?.createsProjects ?? false,
  );
}

const requestKey = () =>
  [...crypto.getRandomValues(new Uint8Array(16))]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");

function messageOf(error: unknown): MessageKey {
  const status = error instanceof BudgetFailure ? error.status : 0;
  if (status === 403) return "np.err.denied";
  if (status === 409) return "np.err.limit";
  if (status === 400 || status === 422) return "np.err.name";
  return "np.err.unconfirmed";
}

/** Creates an empty project from its name. Nothing in it can run or spend yet. */
export function CreateProjectDialog({
  open,
  onOpenChange,
  onCreated,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (project: string) => void;
}) {
  const t = useT();
  const client = useQueryClient();
  const [name, setName] = useState("");
  // A retry of the same name after a lost answer must not create a second project.
  const [request, setRequest] = useState(requestKey);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  return (
    <Dialog open={open} onOpenChange={(o) => !busy && onOpenChange(o)}>
      <DialogContent title={t("x.np.title")} description={t("x.np.d")}>
        <form
          className="grid gap-4"
          onSubmit={async (e) => {
            e.preventDefault();
            if (busy) return;
            setBusy(true);
            setError(null);
            try {
              const id = await humanSession.createProject(name.trim(), request);
              // The list must hold the project before the panel opens it.
              await client.invalidateQueries({ queryKey: projectsKey });
              setName("");
              setRequest(requestKey());
              onOpenChange(false);
              onCreated(id);
            } catch (reason) {
              setError(messageOf(reason));
            } finally {
              setBusy(false);
            }
          }}
        >
          <Field
            label={t("x.np.name")}
            value={name}
            required
            maxLength={120}
            onChange={(e) => {
              setName(e.target.value);
              setRequest(requestKey());
            }}
          />
          {error && (
            <Notice tone="fail" role="alert">
              {t(error)}
            </Notice>
          )}
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              disabled={busy}
              onClick={() => onOpenChange(false)}
            >
              {t("ui.cancel")}
            </Button>
            <Button
              type="submit"
              variant="primary"
              loading={busy}
              disabled={!name.trim()}
            >
              {t("x.np.create")}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
