import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  ArrowRight,
  Boxes,
  Calculator,
  ChevronDown,
  ChevronRight,
  CircleCheck,
  CircleDashed,
  CircleX,
  Cloud,
  CodeXml,
  FileText,
  HeartPulse,
  Lock,
  LockKeyhole,
  MessagesSquare,
  Minus,
  PanelLeft,
  Plus,
  RotateCcw,
  Scan,
  ShieldCheck,
  ShieldOff,
  Sparkles,
  Target,
  Timer,
  Trash2,
  TriangleAlert,
  UserRound,
  X,
} from "lucide-react";
import { cn } from "../../lib/cn";

const ICONS = {
  archive: Archive,
  "archive-restore": ArchiveRestore,
  "arrow-left": ArrowLeft,
  "arrow-right": ArrowRight,
  boxes: Boxes,
  calculator: Calculator,
  "chevron-down": ChevronDown,
  "chevron-right": ChevronRight,
  "circle-check": CircleCheck,
  "circle-dashed": CircleDashed,
  "circle-x": CircleX,
  cloud: Cloud,
  "code-xml": CodeXml,
  "file-text": FileText,
  "heart-pulse": HeartPulse,
  lock: Lock,
  "lock-keyhole": LockKeyhole,
  "messages-square": MessagesSquare,
  minus: Minus,
  "panel-left": PanelLeft,
  plus: Plus,
  "rotate-ccw": RotateCcw,
  scan: Scan,
  "shield-check": ShieldCheck,
  "shield-off": ShieldOff,
  sparkles: Sparkles,
  target: Target,
  timer: Timer,
  "trash-2": Trash2,
  "triangle-alert": TriangleAlert,
  "user-round": UserRound,
  x: X,
} as const;

export type IconName = keyof typeof ICONS;

/**
 * A named Lucide glyph, sized to the surrounding text. For data-driven icons
 * (task kind, attempt state); static icons import the component directly.
 */
export function Icon({
  name,
  className,
}: {
  name: IconName;
  className?: string;
}) {
  const Glyph = ICONS[name];
  return (
    <Glyph aria-hidden className={cn("size-[1.1em] shrink-0", className)} />
  );
}
