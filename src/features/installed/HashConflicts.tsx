import { Eye, PowerOff } from "lucide-react";

import { Button } from "@/components/ui/Button";
import { Panel } from "@/components/ui/Panel";
import type { HashConflict, InstalledMod } from "@/types/mods";

interface HashConflictsProps {
  conflicts: HashConflict[];
  mods?: InstalledMod[];
  busyFolder?: string | null;
  onInspect?: (baseName: string) => void;
  onDisable?: (folderName: string) => void;
}

export function HashConflicts({
  conflicts,
  mods = [],
  busyFolder = null,
  onInspect,
  onDisable,
}: HashConflictsProps) {
  const count = conflicts.length;
  const modByFolder = new Map(mods.map((mod) => [mod.folderName, mod]));

  return (
    <Panel
      eyebrow="Load-order risk"
      title={`${count} hash conflict${count === 1 ? "" : "s"}`}
      description="Enabled mods below override the same texture or mesh hash. 3DMigoto only applies one of them, so disable the ones you do not want active."
    >
      <div className="max-h-[420px] space-y-1.5 overflow-y-auto pr-1">
        {conflicts.map((conflict) => {
          const distinctMods = new Set(
            conflict.mods.map((part) => part.folderName),
          ).size;

          return (
            <details
              key={conflict.hash}
              className="group rounded-lg border border-hot-500/15 bg-hot-500/[0.025] open:border-hot-500/30"
            >
              <summary className="flex cursor-pointer list-none items-center justify-between gap-3 rounded-lg px-3 py-2 transition-colors hover:bg-hot-500/[0.04] [&::-webkit-details-marker]:hidden">
                <span className="font-mono text-[11px] text-hot-400">
                  {conflict.hash}
                </span>
                <span className="font-display text-[9px] uppercase tracking-[0.18em] text-zinc-500">
                  {distinctMods} mod{distinctMods === 1 ? "" : "s"}
                </span>
              </summary>

              <ul className="space-y-1.5 border-t border-hot-500/15 px-3 py-2">
                {conflict.mods.map((part) => {
                  const mod = modByFolder.get(part.folderName);
                  const busy = busyFolder === part.folderName;
                  return (
                    <li
                      key={`${part.folderName}-${part.file}-${part.section}-${part.line}`}
                      className="flex flex-wrap items-center justify-between gap-2 text-[11px] leading-relaxed text-zinc-400"
                    >
                      <div className="min-w-0 flex-1">
                        <span className="font-display tracking-wide text-zinc-200">
                          {part.displayName}
                        </span>
                        <span className="text-zinc-600"> — </span>
                        <span className="font-mono text-[10px] text-zinc-500">
                          {part.file} · {part.section}:{part.line}
                        </span>
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        {mod && onInspect ? (
                          <Button
                            size="sm"
                            variant="ghost"
                            className="h-6 px-2 text-[10px]"
                            onClick={() => onInspect(mod.baseName)}
                          >
                            <Eye className="h-3 w-3" aria-hidden />
                            Inspect
                          </Button>
                        ) : null}
                        {mod?.enabled && onDisable ? (
                          <Button
                            size="sm"
                            variant="outline"
                            className="h-6 px-2 text-[10px]"
                            loading={busy}
                            disabled={busyFolder !== null}
                            onClick={() => onDisable(part.folderName)}
                          >
                            <PowerOff className="h-3 w-3" aria-hidden />
                            Disable
                          </Button>
                        ) : null}
                      </div>
                    </li>
                  );
                })}
              </ul>
            </details>
          );
        })}
      </div>
    </Panel>
  );
}
