import { useT } from "../i18n/locale";
import { Dialog, DialogContent } from "../components/ui/dialog";

const isMac = () => /Mac|iPhone|iPad/.test(navigator.platform);

/** The shortcuts that exist; every action also works with Tab and Enter. */
export function HelpDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  const rows: [string, string][] = [
    [isMac() ? "⌘ K" : "Ctrl K", t("shell.help.palette")],
    ["?", t("shell.help.help")],
    ["Esc", t("shell.help.escape")],
    ["Tab", t("shell.help.skip")],
  ];
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        title={t("shell.help.title")}
        description={t("shell.help.lead")}
      >
        <dl className="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-3 text-sm">
          {rows.map(([keys, label]) => (
            <div key={keys} className="contents">
              <dt>
                <kbd className="rounded-[6px] border border-line bg-raised px-2 py-0.5 font-mono text-xs">
                  {keys}
                </kbd>
              </dt>
              <dd className="text-ink">{label}</dd>
            </div>
          ))}
        </dl>
      </DialogContent>
    </Dialog>
  );
}
