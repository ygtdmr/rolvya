import { ReadError } from "./client";

export interface KeyReference {
  connection: string;
  account: string;
  record: string;
  version: number;
}
export type ConsentStatus = "registered" | "expired" | "revoked";
/** What the controller host is configured for, and what the Owner consented to. */
export interface RepositorySetup {
  app: number;
  installation: number;
  repository: number;
  mode: "read_only" | "publish";
  /** Controller time, Unix seconds. */
  now: number;
  /** Encrypted App keys on the host; null until the host stored them. */
  keys: { signing_key: KeyReference; webhook_secret: KeyReference } | null;
  version: number;
  consent: {
    /** Whether it covers the App, installation and repository above. */
    matches: boolean;
    status: ConsentStatus;
    location: string;
    branch: string;
    prefixes: string[];
    until: number;
  } | null;
}
export interface RepositoryChoice {
  location: string;
  branch: string;
  prefixes: string[];
  days: number;
}
/** The staged binding the Owner proves; the controller keeps the binding itself. */
export interface RepositoryProposal {
  proposal: string;
  digest: string;
  confirm: true;
}

const record = (v: unknown): Record<string, unknown> => {
  if (!v || typeof v !== "object" || Array.isArray(v))
    throw new ReadError("invalid");
  return v as Record<string, unknown>;
};
const positive = (v: unknown): v is number =>
  Number.isSafeInteger(v) && Number(v) > 0;
const text = (v: unknown, max: number): v is string =>
  typeof v === "string" && v.length > 0 && v.length <= max;

function key(raw: unknown): KeyReference {
  const { connection, account, record: name, version } = record(raw);
  if (
    !text(connection, 128) ||
    !text(account, 128) ||
    !text(name, 128) ||
    !positive(version)
  )
    throw new ReadError("invalid");
  return { connection, account, record: name, version };
}
/** `null` when this controller has no GitHub configuration. */
export function parseRepositorySetup(
  value: Record<string, unknown>,
): RepositorySetup | null {
  if (value.schema !== 1 || value.setup === undefined)
    throw new ReadError("invalid");
  if (value.setup === null) return null;
  const s = record(value.setup);
  const { app, installation, repository, mode, now, version } = s;
  if (
    !positive(app) ||
    !positive(installation) ||
    !positive(repository) ||
    (mode !== "read_only" && mode !== "publish") ||
    !positive(now) ||
    !(version === 0 || positive(version)) ||
    s.keys === undefined ||
    s.consent === undefined
  )
    throw new ReadError("invalid");
  let keys: RepositorySetup["keys"] = null;
  if (s.keys !== null) {
    const k = record(s.keys);
    keys = {
      signing_key: key(k.signing_key),
      webhook_secret: key(k.webhook_secret),
    };
  }
  let consent: RepositorySetup["consent"] = null;
  if (s.consent !== null) {
    const { matches, status, location, branch, prefixes, until } = record(
      s.consent,
    );
    if (
      typeof matches !== "boolean" ||
      (status !== "registered" &&
        status !== "expired" &&
        status !== "revoked") ||
      !text(location, 201) ||
      !text(branch, 120) ||
      !Array.isArray(prefixes) ||
      !prefixes.every((p) => text(p, 241)) ||
      !positive(until)
    )
      throw new ReadError("invalid");
    consent = {
      matches,
      status,
      location,
      branch,
      prefixes: prefixes as string[],
      until,
    };
  }
  return { app, installation, repository, mode, now, keys, version, consent };
}
export function parseRepositoryProposal(
  value: Record<string, unknown>,
): RepositoryProposal {
  const { proposal, digest } = value;
  if (
    value.schema !== 1 ||
    value.state !== "prepared" ||
    typeof proposal !== "string" ||
    !/^[a-f0-9]{32}$/.test(proposal) ||
    typeof digest !== "string" ||
    !/^[a-f0-9]{64}$/.test(digest)
  )
    throw new ReadError("invalid");
  return { proposal, digest, confirm: true };
}
/** Folders one per comma or line, each with exactly one closing slash. */
export function folders(input: string): string[] {
  return [
    ...new Set(
      input
        .split(/[,\n]/)
        .map((p) => p.trim().replace(/\/+$/, ""))
        .filter(Boolean)
        .map((p) => `${p}/`),
    ),
  ];
}
/** The exact binding for the configured identities; permissions are fixed. */
export function repositoryBinding(
  project: string,
  setup: RepositorySetup,
  choice: RepositoryChoice,
): Record<string, unknown> {
  if (!setup.keys) throw new ReadError("invalid");
  return {
    project,
    app: setup.app,
    installation: setup.installation,
    repository: setup.repository,
    location: choice.location,
    source_branch: choice.branch,
    permissions: {
      contents: "write",
      metadata: "read",
      pull_requests: "write",
    },
    namespace: "RolvyaAttemptsV1",
    allowed_prefixes: choice.prefixes,
    ...setup.keys,
    expected_version: setup.version,
    valid_until: setup.now + choice.days * 86400,
    enabled: true,
  };
}
