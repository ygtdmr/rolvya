import type { HTMLAttributes, TdHTMLAttributes, ThHTMLAttributes } from "react";
import { cn } from "../../lib/cn";

/** Two-line rows, small grey headers, right-aligned tabular numbers. */
export function Table({
  className,
  label,
  ...props
}: HTMLAttributes<HTMLTableElement> & {
  /** Names the scroll region so keyboard users can reach a table without controls. */
  label?: string;
}) {
  return (
    <div
      className="-mx-2 overflow-x-auto rounded-control focus-visible:ring-2 focus-visible:ring-focus focus-visible:outline-none"
      {...(label ? { role: "region", "aria-label": label, tabIndex: 0 } : {})}
    >
      <table
        className={cn(
          "w-full border-separate border-spacing-0 text-sm",
          className,
        )}
        {...props}
      />
    </div>
  );
}
export function Th({
  className,
  numeric,
  ...props
}: ThHTMLAttributes<HTMLTableCellElement> & { numeric?: boolean }) {
  return (
    <th
      scope="col"
      className={cn(
        "border-b border-line px-2 pb-2 text-left text-xs font-normal text-muted",
        numeric && "text-right",
        className,
      )}
      {...props}
    />
  );
}
export function Tr({
  className,
  interactive,
  ...props
}: HTMLAttributes<HTMLTableRowElement> & { interactive?: boolean }) {
  return (
    <tr
      className={cn(
        "[&>td]:border-b [&>td]:border-line last:[&>td]:border-0",
        interactive &&
          "cursor-pointer transition-colors duration-(--duration-fast) hover:bg-raised hover:shadow-raised",
        className,
      )}
      {...props}
    />
  );
}
export function Td({
  className,
  numeric,
  ...props
}: TdHTMLAttributes<HTMLTableCellElement> & { numeric?: boolean }) {
  return (
    <td
      className={cn(
        "px-2 py-3 align-middle text-ink",
        numeric && "text-right tabular",
        className,
      )}
      {...props}
    />
  );
}
/** Main text over a grey second line inside one cell. */
export function TwoLine({
  primary,
  secondary,
}: {
  primary: React.ReactNode;
  secondary?: React.ReactNode;
}) {
  return (
    <span className="block min-w-0">
      <span className="block truncate">{primary}</span>
      {secondary && (
        <span className="block truncate text-xs text-muted">{secondary}</span>
      )}
    </span>
  );
}
