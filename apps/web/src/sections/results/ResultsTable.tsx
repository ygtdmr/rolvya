import type { Result, Task } from "../../api/model";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { StatusChip } from "../../components/ui/status-chip";
import { Table, Td, Th, Tr, TwoLine } from "../../components/ui/table";
import { PUB_TONE, pubState, VERIFICATION_TONE } from "./verification";

/** Result rows; a row opens the provenance sheet. Refs are text, never links. */
export function ResultsTable(props: {
  results: Result[];
  tasks: Map<string, Task>;
  onSelect: (id: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  return (
    <Table>
      <thead>
        <tr>
          <Th>{t("res.col.task")}</Th>
          <Th>{t("res.col.verification")}</Th>
          <Th>{t("res.col.published")}</Th>
          <Th>{t("res.col.ref")}</Th>
          <Th>{t("res.col.at")}</Th>
        </tr>
      </thead>
      <tbody>
        {props.results.map((r) => {
          const pub = pubState(r);
          const verified = r.accepted && r.verification === "passed";
          return (
            <Tr key={r.id} interactive onClick={() => props.onSelect(r.id)}>
              <Td className="max-w-80">
                <button
                  type="button"
                  className="block w-full text-left outline-none focus-visible:underline"
                  onClick={(e) => {
                    e.stopPropagation();
                    props.onSelect(r.id);
                  }}
                >
                  <TwoLine
                    primary={props.tasks.get(r.task)?.title ?? r.task}
                    secondary={<code className="font-mono">{r.attempt}</code>}
                  />
                </button>
              </Td>
              <Td>
                <StatusChip
                  tone={verified ? "ok" : VERIFICATION_TONE[r.verification]}
                >
                  {t(verified ? "res.badge.accepted" : "res.badge.unverified")}
                </StatusChip>
                <span className="ms-2 text-xs text-muted">
                  {t(`res.verification.${r.verification}` as MessageKey)}
                </span>
              </Td>
              <Td>
                <StatusChip tone={PUB_TONE[pub]}>
                  {t(`res.pub.${pub}` as MessageKey)}
                </StatusChip>
              </Td>
              <Td className="max-w-64 truncate">
                {r.ref ? (
                  <code className="font-mono text-xs" title={r.ref}>
                    {r.ref}
                  </code>
                ) : (
                  "—"
                )}
              </Td>
              <Td className="whitespace-nowrap text-muted">{f.date(r.at)}</Td>
            </Tr>
          );
        })}
      </tbody>
    </Table>
  );
}
