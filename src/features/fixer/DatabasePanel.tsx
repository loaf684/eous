import { useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Database,
  Download,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Notice } from "@/components/ui/Notice";
import { Panel } from "@/components/ui/Panel";
import { Switch } from "@/components/ui/Switch";
import { formatDate, formatIsoDate } from "@/lib/format";
import { useFixerStore } from "@/store/fixer";
import { useSettingsStore } from "@/store/settings";
import type { FixerDatabaseState } from "@/types/fixer";

const STATUS_LABEL: Record<FixerDatabaseState, string> = {
  unchecked: "Not checked",
  current: "Current",
  available: "Update available",
  incompatible: "Not installable",
  error: "Check failed",
};

function shortRevision(revision: string | null): string {
  return revision ? revision.slice(0, 8) : "—";
}

/**
 * Signed fixer-database status and controls.
 *
 * Updating downloads data only: a versioned JSON database plus its detached
 * minisign signature. Upstream Python is never fetched or executed by the app.
 * The previous database stays active unless a newer payload passes the
 * signature, schema, size, game and monotonic-version checks and survives the
 * staged read-back.
 */
export function DatabasePanel() {
  const database = useFixerStore((state) => state.database);
  const loading = useFixerStore((state) => state.databaseLoading);
  const updating = useFixerStore((state) => state.databaseUpdating);
  const error = useFixerStore((state) => state.databaseError);
  const check = useFixerStore((state) => state.checkDatabase);
  const update = useFixerStore((state) => state.updateDatabase);
  const loadDatabase = useFixerStore((state) => state.loadDatabase);

  const view = useSettingsStore((state) => state.view);
  const settings = view?.settings ?? null;
  const saveSettings = useSettingsStore((state) => state.save);
  const [savingToggle, setSavingToggle] = useState(false);

  if (!database) {
    if (!error) return null;

    return (
      <Notice
        className="mt-6"
        tone="warning"
        title="Fixer database status is unavailable"
        message={`${error} Fixing still works from the bundled database.`}
      />
    );
  }

  const status = database.status;
  const busy = loading || updating;
  const coveredGame =
    view?.games.find((game) => game.id === database.game)?.game ?? null;

  async function toggleAutoUpdate(checked: boolean) {
    if (!settings || savingToggle) return;
    setSavingToggle(true);
    const saved = await saveSettings({ ...settings, fixerAutoUpdate: checked });
    setSavingToggle(false);
    if (saved) void loadDatabase();
  }

  const statusMessage =
    status === "available" ? (
      <>
        v{database.latestVersion} has been published. The update downloads a
        signed JSON database only, then verifies its signature, schema, game
        version and monotonic version before switching. The active v
        {database.activeVersion} keeps working until that succeeds.
      </>
    ) : status === "current" ? (
      <>
        The active v{database.activeVersion} is the newest published database.
        Scanning and fixing use it directly.
      </>
    ) : status === "incompatible" ? (
      <>
        The published database v{database.latestVersion} targets game version{" "}
        {database.latestGameVersion ?? "unknown"}, which is older than the active
        v{database.activeVersion} game version {database.activeGameVersion}. The
        installer refuses an older game version, so nothing is offered.
      </>
    ) : status === "error" ? (
      <>
        The last check failed:{" "}
        {database.lastError ?? "the published feed could not be read"}. The
        active v{database.activeVersion} is unchanged; offline fixing keeps
        working.
      </>
    ) : (
      <>
        Not checked yet. Automatic checks run on launch at most once every six
        hours. The bundled database works without ever completing a check.
      </>
    );

  return (
    <Panel
      className="mt-6"
      eyebrow="Signed data feed"
      title="Fixer database"
      description={
        coveredGame
          ? `Fix mappings are versioned JSON data from the ZZZ-Mod-Fixer project, so this database covers ${coveredGame}. Eous verifies a repository signature before using an update; it never downloads or runs upstream Python.`
          : "Fix mappings are versioned JSON data from the ZZZ-Mod-Fixer project. Eous verifies a repository signature before using an update; it never downloads or runs upstream Python."
      }
      action={
        <div className="flex shrink-0 flex-wrap items-center gap-2">
          <Badge
            tone={
              status === "current"
                ? "acid"
                : status === "available"
                  ? "cyan"
                  : status === "error"
                    ? "hot"
                    : "muted"
            }
          >
            {STATUS_LABEL[status]}
          </Badge>
          <Button
            size="sm"
            variant="outline"
            loading={loading}
            disabled={busy}
            onClick={() => void check(true)}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden />
            Check now
          </Button>
          <Button
            size="sm"
            variant={status === "available" ? "primary" : "outline"}
            loading={updating}
            disabled={busy}
            onClick={() => void update()}
          >
            <Download className="h-3.5 w-3.5" aria-hidden />
            Update fixer database
          </Button>
        </div>
      }
    >
      <dl className="grid gap-x-6 gap-y-4 sm:grid-cols-2">
        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Active database
          </dt>
          <dd className="mt-1 flex items-center gap-2 font-mono text-[11px] text-zinc-300">
            <Database className="h-3.5 w-3.5 text-acid-400/80" aria-hidden />v
            {database.activeVersion}
            <span className="text-zinc-600">
              · {database.hashCount} hashes · {database.characters} characters
            </span>
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            game {database.activeGameVersion} ·{" "}
            {database.activeOrigin === "installed"
              ? "downloaded and verified"
              : "bundled offline fallback"} ·{" "}
            {shortRevision(database.activeRef)}
          </dd>
        </div>

        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Latest published
          </dt>
          <dd className="mt-1 truncate font-mono text-[11px] text-zinc-300">
            {database.latestVersion !== null
              ? `v${database.latestVersion} · game ${database.latestGameVersion ?? "?"} · ${shortRevision(database.latestRef)}`
              : "Not checked yet"}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            {database.latestRefDate
              ? `source ${formatIsoDate(database.latestRefDate)}`
              : "no signed manifest read"}
          </dd>
        </div>

        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Last checked
          </dt>
          <dd className="mt-1 font-mono text-[11px] text-zinc-300">
            {database.lastAttemptAt
              ? formatDate(database.lastAttemptAt)
              : "Never"}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            {database.lastSuccessAt
              ? `last success ${formatDate(database.lastSuccessAt)}`
              : "no successful check yet"}
          </dd>
        </div>

        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Installed by update
          </dt>
          <dd className="mt-1 font-mono text-[11px] text-zinc-300">
            {database.installedVersion !== null
              ? `v${database.installedVersion}`
              : "None · bundled asset active"}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            {database.lastInstalledAt
              ? formatDate(database.lastInstalledAt)
              : "no downloaded database yet"}
          </dd>
        </div>
      </dl>

      <p className="mt-5 flex items-start gap-2 border-t border-ink-700/60 pt-4 text-[12px] leading-relaxed text-zinc-400">
        {status === "error" ? (
          <AlertTriangle
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-hot-400"
            aria-hidden
          />
        ) : (
          <CheckCircle2
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-acid-400/80"
            aria-hidden
          />
        )}
        <span>{statusMessage}</span>
      </p>

      {database.lastError ? (
        <Notice
          className="mt-4"
          tone="warning"
          title="The last database check or update failed"
          message={`${database.lastError} The active database was not replaced.`}
        />
      ) : null}

      {error ? (
        <Notice
          className="mt-4"
          tone="warning"
          title="Could not refresh the database status"
          message={`${error} The last known status is shown above.`}
        />
      ) : null}

      <div className="mt-5 flex flex-wrap items-start justify-between gap-4 border-t border-ink-700/60 pt-4">
        <div className="min-w-0">
          <p className="text-[12px] font-medium text-zinc-200">
            Automatic updates
          </p>
          <p className="mt-1 max-w-xl text-[11px] leading-relaxed text-zinc-500">
            On launch, check the signed feed and install a newer database
            automatically. Turning this off suppresses only automatic checks;
            Check now and Update fixer database still work.
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {savingToggle ? (
            <span className="font-mono text-[10px] text-zinc-600">saving…</span>
          ) : null}
          <Switch
            checked={database.autoUpdate}
            disabled={!settings || savingToggle}
            onCheckedChange={(checked) => void toggleAutoUpdate(checked)}
            label="Automatic fixer database updates"
          />
        </div>
      </div>

      <p className="mt-4 flex items-start gap-2 text-[11px] leading-relaxed text-zinc-600">
        <ShieldCheck
          className="mt-0.5 h-3.5 w-3.5 shrink-0 text-acid-400/70"
          aria-hidden
        />
        Updates are signed with the repository release key over a
        database-specific envelope. Signature verification cannot be disabled,
        downgrades are refused, and an invalid, offline or older payload leaves
        the previous database active.
      </p>
    </Panel>
  );
}