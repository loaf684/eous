import { useState } from "react";
import type { LucideIcon } from "lucide-react";
import { Check, Copy, FileJson, HardDrive, ScrollText } from "lucide-react";

import { IconButton } from "@/components/ui/IconButton";
import { Panel } from "@/components/ui/Panel";
import type { AppPaths } from "@/types/settings";

interface StorageSectionProps {
  paths: AppPaths;
}

export function StorageSection({ paths }: StorageSectionProps) {
  return (
    <Panel
      eyebrow="Local data"
      title="Storage & logs"
      description="Configuration and logs stay on this machine. Eous never uploads telemetry."
    >
      <dl className="space-y-3.5">
        <PathRow icon={FileJson} label="Settings file" value={paths.settingsFile} copyable />
        <PathRow icon={ScrollText} label="Log folder" value={paths.logDir} copyable />
        <PathRow
          icon={HardDrive}
          label="App version"
          value={`Eous ${paths.appVersion} · Tauri 2`}
        />
      </dl>
    </Panel>
  );
}

interface PathRowProps {
  icon: LucideIcon;
  label: string;
  value: string;
  copyable?: boolean;
}

function PathRow({ icon: Icon, label, value, copyable = false }: PathRowProps) {
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(value).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };

  return (
    <div className="flex items-start justify-between gap-3">
      <div className="flex min-w-0 items-start gap-3">
        <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0 text-zinc-600" aria-hidden />
        <div className="min-w-0">
          <dt className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
            {label}
          </dt>
          <dd className="mt-0.5 break-all font-mono text-[11px] text-zinc-300">
            {value}
          </dd>
        </div>
      </div>
      {copyable ? (
        <IconButton
          label={copied ? "Copied path" : `Copy ${label.toLowerCase()}`}
          onClick={handleCopy}
          className="shrink-0"
        >
          {copied ? (
            <Check className="h-3.5 w-3.5 text-acid-300" aria-hidden />
          ) : (
            <Copy className="h-3.5 w-3.5" aria-hidden />
          )}
        </IconButton>
      ) : null}
    </div>
  );
}
