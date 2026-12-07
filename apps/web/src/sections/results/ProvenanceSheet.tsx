import type { ReactNode } from "react";
import { CircleCheck, CircleDashed, CircleX } from "lucide-react";
import type { Result, Task } from "../../api/model";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { Sheet, SheetContent } from "../../components/ui/sheet";
import { Notice } from "../../components/ui/notice";
import { cn } from "../../lib/cn";
import { pubState } from "./verification";

type StepState = "ok" | "fail" | "off";
const STEP_ICON = { ok: CircleCheck, fail: CircleX, off: CircleDashed };

/** The five-step provenance chain of one result: attempt to isolated ref. */
export function ProvenanceSheet(props: {
  result: Result | null;
  task: Task | undefined;
  onClose: () => void;
  onOpenTask: (id: string) => void;
}) {
  const r = props.result;
  return (
    <Sheet open={r !== null} onOpenChange={(open) => !open && props.onClose()}>
      {r && (
        <SheetContent title={props.task?.title ?? r.task} description={r.id}>
          <Chain result={r} onOpenTask={props.onOpenTask} />
        </SheetContent>
      )}
    </Sheet>
  );
}

function Chain({
  result: r,
  onOpenTask,
}: {
  result: Result;
  onOpenTask: (id: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const pub = pubState(r);
  const steps: { key: MessageKey; state: StepState; value: ReactNode }[] = [
    {
      key: "res.step.attempt",
      state: "ok",
      value: (
        <button
          type="button"
          className="underline-offset-2 hover:underline"
          onClick={() => onOpenTask(r.task)}
        >
          <code className="font-mono">{r.attempt}</code>
        </button>
      ),
    },
    {
      key: "res.step.manifest",
      state: "ok",
      value: (
        <code className="font-mono" title={r.sha256}>
          {r.sha256.slice(0, 8)}…{r.sha256.slice(-4)}
        </code>
      ),
    },
    {
      key: "res.step.checks",
      state:
        r.verification === "passed"
          ? "ok"
          : r.verification === "failed"
            ? "fail"
            : "off",
      value: (
        <>
          {t(`res.verification.${r.verification}` as MessageKey)}
          {r.tests.length > 0 && ` · ${t("res.tests", { n: r.tests.length })}`}
        </>
      ),
    },
    {
      key: "res.step.acceptance",
      state: r.accepted ? "ok" : r.verification === "pending" ? "off" : "fail",
      value: t(
        r.accepted
          ? "res.accepted"
          : r.verification === "pending"
            ? "res.pending"
            : "res.rejected",
      ),
    },
    {
      key: "res.step.publication",
      state:
        pub === "published"
          ? "ok"
          : pub === "blocked" || pub === "unknown"
            ? "fail"
            : "off",
      value: (
        <>
          {t(`res.pub.${pub}` as MessageKey)}
          {r.ref && (
            <code className="mt-1 block font-mono text-xs break-all">
              {r.ref}
            </code>
          )}
        </>
      ),
    },
  ];
  return (
    <div className="grid gap-6">
      <ol aria-label={t("res.chain")} className="grid gap-0">
        {steps.map((s, i) => {
          const Icon = STEP_ICON[s.state];
          return (
            <li
              key={s.key}
              data-state={s.state}
              className="relative flex gap-3 pb-5 last:pb-0"
            >
              {i < steps.length - 1 && (
                <span
                  aria-hidden
                  className="absolute top-6 bottom-0 left-[11px] w-px bg-line"
                />
              )}
              <Icon
                aria-hidden
                className={cn(
                  "relative size-6 shrink-0 rounded-full bg-card p-0.5",
                  s.state === "ok" && "text-tone-ok",
                  s.state === "fail" && "text-tone-critical",
                  s.state === "off" && "text-subtle",
                )}
              />
              <div className="min-w-0 text-sm">
                <div className="text-xs text-muted">{t(s.key)}</div>
                <div>{s.value}</div>
              </div>
            </li>
          );
        })}
      </ol>
      <p className="text-xs text-muted">
        {f.date(r.at)}
        {r.epoch !== undefined && ` · ${t("exec.live.epoch")} ${r.epoch}`}
      </p>
      {r.tests.length > 0 && (
        <details className="text-sm">
          <summary className="cursor-pointer">
            {t("res.tests", { n: r.tests.length })}
          </summary>
          <ul className="mt-2 grid gap-1">
            {r.tests.map((x) => (
              <li key={x}>
                <code className="font-mono text-xs">{x}</code>
              </li>
            ))}
          </ul>
        </details>
      )}
      {r.acceptance && <p className="text-sm text-muted">{r.acceptance}</p>}
      {r.verification === "failed" && (
        <Notice tone="fail">{t("res.failedNote")}</Notice>
      )}
    </div>
  );
}
