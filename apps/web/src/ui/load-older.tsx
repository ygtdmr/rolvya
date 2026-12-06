import { useT } from "../i18n/locale";
import { Button } from "./kit";

/**
 * Loads the next page of older records with the controller's opaque cursor.
 * One request at a time; a failed page never claims more records exist.
 */
export function LoadOlder(props: {
  next: string | null | undefined;
  busy: boolean;
  onLoad: (cursor: string) => void;
}) {
  const t = useT();
  if (!props.next) return null;
  const cursor = props.next;
  return (
    <Button
      variant="ghost"
      icon="chevrons-down"
      className="rv-load-older"
      loading={props.busy}
      onClick={() => props.onLoad(cursor)}
    >
      {t("page.older")}
    </Button>
  );
}
