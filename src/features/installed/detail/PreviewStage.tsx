import { Suspense, lazy, type MutableRefObject, type ReactNode } from "react";
import {
  Box,
  Camera,
  Image as ImageIcon,
  Layers,
  Loader2,
  Maximize2,
  Minimize2,
  RefreshCw,
  RotateCcw,
  RotateCw,
  Sparkles,
} from "lucide-react";

import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { cn } from "@/lib/cn";
import { usePrivacyStore } from "@/store/privacy";
import type { InstalledMod } from "@/types/mods";
import type {
  CameraPreset,
  MeshPreview,
  PreviewToggle,
  ShadingMode,
  StageBackdrop,
} from "@/types/preview";
import { CarouselButton, StageToggle, ViewerTab } from "./Primitives";
import { PartChips, PreviewTogglePanel } from "./ToggleControls";

const ModelViewer = lazy(() =>
  import("@/features/preview/ModelViewer").then((module) => ({
    default: module.ModelViewer,
  })),
);

export type ViewerMode = "image" | "3d";

const SHADING_OPTIONS: { value: ShadingMode; label: string; title: string }[] = [
  { value: "studio", label: "Studio", title: "3-point studio PBR lighting + subtle rim (1)" },
  { value: "anime", label: "Anime", title: "Stylized warm-shadow cel shading + rim (2)" },
  { value: "flat", label: "Flat", title: "Unlit diffuse texture view (3)" },
];

const BACKDROP_OPTIONS: { value: StageBackdrop; label: string; swatch: string }[] = [
  { value: "dark", label: "Dark studio backdrop", swatch: "bg-[#1a212c]" },
  { value: "neutral", label: "Neutral mid-grey backdrop", swatch: "bg-[#434a56]" },
  { value: "light", label: "Light studio backdrop", swatch: "bg-[#dde2eb]" },
];

const CAMERA_PRESETS: { value: CameraPreset; label: string }[] = [
  { value: "front", label: "Front" },
  { value: "back", label: "Back" },
  { value: "face", label: "Face" },
];

export function warmModelViewerChunk(): void {
  void import("@/features/preview/ModelViewer");
}

interface PreviewStageProps {
  mod: InstalledMod;
  viewerMode: ViewerMode;
  onViewerModeChange: (mode: ViewerMode) => void;
  stageExpanded: boolean;
  onToggleExpanded: () => void;
  images: string[];
  activeImage: number;
  onActiveImageChange: (index: number | ((current: number) => number)) => void;
  brokenImages: Record<string, boolean>;
  onMarkBrokenImage: (url: string) => void;
  previewForMod: MeshPreview | null;
  previewBusy: boolean;
  previewFailure: string | null;
  hasPreviewParts: boolean;
  partsWithoutDiffuse: number;
  mispairedParts: string[];
  undecodedTextures: string[];
  hiddenParts: string[];
  wireframe: boolean;
  outline: boolean;
  pbrMaps: boolean;
  hasAuxMaps: boolean;
  shadingMode: ShadingMode;
  backdrop: StageBackdrop;
  turntable: boolean;
  showFloor: boolean;
  yawOffset: number;
  cameraPreset: { preset: CameraPreset; seq: number } | null;
  captureRef: MutableRefObject<(() => Promise<Uint8Array | null>) | null>;
  capturingSnapshot: boolean;
  togglesDirty: boolean;
  togglesOverridden: boolean;
  toggleValues: Record<string, string>;
  savedValues: Record<string, string>;
  toggleSearch: string;
  onToggleSearchChange: (search: string) => void;
  filteredToggles: PreviewToggle[];
  railCollapsed: boolean;
  onRailCollapsedChange: (collapsed: boolean) => void;
  toggleActions: ReactNode;
  onReloadPreview: () => void;
  onSetShadingMode: (mode: ShadingMode) => void;
  onSetBackdrop: (backdrop: StageBackdrop) => void;
  onTriggerCameraPreset: (preset: CameraPreset) => void;
  onSetTurntable: (enabled: boolean) => void;
  onRotateYaw90: () => void;
  onSetShowFloor: (enabled: boolean) => void;
  onSetOutline: (enabled: boolean) => void;
  onSetPbrMaps: (enabled: boolean) => void;
  onSetWireframe: (enabled: boolean) => void;
  onCaptureSnapshot: () => void;
  onSelectToggle: (name: string, value: string) => void;
  onTogglePart: (name: string) => void;
  onSoloPart: (name: string) => void;
  onShowAllParts: () => void;
}

export function PreviewStage({
  mod,
  viewerMode,
  onViewerModeChange,
  stageExpanded,
  onToggleExpanded,
  images,
  activeImage,
  onActiveImageChange,
  brokenImages,
  onMarkBrokenImage,
  previewForMod,
  previewBusy,
  previewFailure,
  hasPreviewParts,
  partsWithoutDiffuse,
  mispairedParts,
  undecodedTextures,
  hiddenParts,
  wireframe,
  outline,
  pbrMaps,
  hasAuxMaps,
  shadingMode,
  backdrop,
  turntable,
  showFloor,
  yawOffset,
  cameraPreset,
  captureRef,
  capturingSnapshot,
  togglesDirty,
  togglesOverridden,
  toggleValues,
  savedValues,
  toggleSearch,
  onToggleSearchChange,
  filteredToggles,
  railCollapsed,
  onRailCollapsedChange,
  toggleActions,
  onReloadPreview,
  onSetShadingMode,
  onSetBackdrop,
  onTriggerCameraPreset,
  onSetTurntable,
  onRotateYaw90,
  onSetShowFloor,
  onSetOutline,
  onSetPbrMaps,
  onSetWireframe,
  onCaptureSnapshot,
  onSelectToggle,
  onTogglePart,
  onSoloPart,
  onShowAllParts,
}: PreviewStageProps) {
  const blurPreviews = usePrivacyStore((state) => state.blurPreviews);
  const visibleImage = images[activeImage];
  const showImage = Boolean(visibleImage) && !brokenImages[visibleImage];

  return (
    <section
      aria-label="Preview"
      className={
        stageExpanded
          ? "fixed inset-0 z-[75] flex flex-col bg-ink-950"
          : "relative"
      }
    >
      <div
        className={cn(
          "relative w-full overflow-hidden bg-gradient-to-b from-ink-850 to-ink-950",
          stageExpanded
            ? "min-h-0 flex-1 border-0"
            : "aspect-[16/10] border-b border-ink-800/80",
        )}
      >
        {viewerMode === "3d" ? (
          <div className="absolute inset-0">
            {previewForMod && previewForMod.parts.length > 0 ? (
              <Suspense
                fallback={
                  <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                    <Loader2 className="h-5 w-5 animate-spin text-acid-400" aria-hidden />
                    <p className="text-[11px] text-zinc-500">Loading 3D viewer…</p>
                  </div>
                }
              >
                <ModelViewer
                  parts={previewForMod.parts}
                  textures={previewForMod.textures}
                  hiddenParts={hiddenParts}
                  wireframe={wireframe}
                  outline={outline}
                  pbrMaps={pbrMaps}
                  shadingMode={shadingMode}
                  backdrop={backdrop}
                  turntable={turntable}
                  showFloor={showFloor}
                  yawOffset={yawOffset}
                  cameraPreset={cameraPreset}
                  captureRef={captureRef}
                  importer={previewForMod.importer}
                  frameKey={mod.folderName}
                  className="h-full w-full border-0"
                />
              </Suspense>
            ) : previewBusy ? (
              <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                <Loader2 className="h-5 w-5 animate-spin text-acid-400" aria-hidden />
                <p className="text-[11px] text-zinc-500">Decoding mesh buffers…</p>
              </div>
            ) : previewFailure ? (
              <div className="flex h-full flex-col items-center justify-center gap-2 px-8 text-center">
                <Box className="h-5 w-5 text-zinc-600" aria-hidden />
                <p className="text-[11px] font-medium text-zinc-400">
                  3D preview unavailable
                </p>
                <p className="max-h-16 overflow-y-auto text-[10px] leading-relaxed text-zinc-600">
                  {previewFailure}
                </p>
                <Button size="sm" variant="outline" onClick={onReloadPreview}>
                  Try again
                </Button>
              </div>
            ) : (
              <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                <Box className="h-5 w-5 text-zinc-600" aria-hidden />
                <p className="text-[11px] text-zinc-500">
                  No mesh buffers found in this mod.
                </p>
              </div>
            )}
          </div>
        ) : showImage ? (
          <img
            src={visibleImage}
            alt={`${mod.displayName} preview`}
            className={cn(
              "h-full w-full object-contain transition-[filter] duration-200",
              blurPreviews && "scale-105 blur-2xl",
            )}
            onError={() => onMarkBrokenImage(visibleImage)}
          />
        ) : (
          <div className="flex h-full w-full flex-col items-center justify-center gap-2 bg-gradient-to-br from-ink-800 via-ink-850 to-ink-900 text-center">
            <span className="font-display text-5xl font-bold text-acid-400/25">
              {(mod.displayName.trim() || mod.baseName).slice(0, 1).toUpperCase()}
            </span>
            <span className="text-[10px] uppercase tracking-[0.16em] text-zinc-600">
              No preview image
            </span>
          </div>
        )}

        {stageExpanded ? (
          <div
            className="pointer-events-none absolute left-1/2 top-3 z-10 max-w-[45%] -translate-x-1/2 truncate rounded-full border border-white/10 bg-ink-950/75 px-3 py-1 text-[10px] font-medium text-zinc-300 backdrop-blur"
            title={mod.displayName}
          >
            {mod.displayName}
          </div>
        ) : null}

        {viewerMode === "3d" && previewBusy && previewForMod ? (
          <div className="pointer-events-none absolute left-1/2 top-12 z-20 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-acid-400/30 bg-ink-950/85 px-3 py-1 text-[10px] font-medium text-acid-300 shadow-pop backdrop-blur">
            <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
            Updating mesh…
          </div>
        ) : null}

        {viewerMode === "3d" && previewForMod && hasPreviewParts ? (
          <div
            className={cn(
              "absolute bottom-3 left-1/2 z-10 flex max-w-[calc(100%-1.5rem)] -translate-x-1/2 flex-wrap items-center justify-center gap-1 rounded-full border border-white/10 bg-ink-950/80 px-2 py-1 shadow-pop backdrop-blur",
              stageExpanded && !railCollapsed && "left-[calc(50%+138px)]",
            )}
          >
            <div className="flex items-center gap-0.5" role="group" aria-label="Shading mode">
              {SHADING_OPTIONS.map((option) => (
                <StageToggle
                  key={option.value}
                  active={shadingMode === option.value}
                  label={option.label}
                  title={option.title}
                  onClick={() => onSetShadingMode(option.value)}
                />
              ))}
            </div>
            <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
            <div className="flex items-center gap-1 px-0.5" role="group" aria-label="Backdrop">
              {BACKDROP_OPTIONS.map((option) => (
                <button
                  key={option.value}
                  type="button"
                  onClick={() => onSetBackdrop(option.value)}
                  aria-label={option.label}
                  aria-pressed={backdrop === option.value}
                  title={option.label}
                  className={cn(
                    "h-3.5 w-3.5 rounded-full border transition-transform",
                    option.swatch,
                    backdrop === option.value
                      ? "scale-110 border-acid-400 ring-1 ring-acid-400/50"
                      : "border-white/25 hover:scale-105",
                  )}
                />
              ))}
            </div>
            <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
            <div className="flex items-center gap-0.5" role="group" aria-label="Camera angle">
              {CAMERA_PRESETS.map((preset) => (
                <button
                  key={preset.value}
                  type="button"
                  onClick={() => onTriggerCameraPreset(preset.value)}
                  title={`Move camera to ${preset.label.toLowerCase()} view`}
                  className="rounded-full px-1.5 py-0.5 text-[9px] font-medium uppercase tracking-[0.1em] text-zinc-400 transition-colors hover:bg-white/5 hover:text-zinc-100"
                >
                  {preset.label}
                </button>
              ))}
              <button
                type="button"
                onClick={() => onTriggerCameraPreset("front")}
                title="Reset camera framing (R)"
                aria-label="Reset camera framing"
                className="rounded-full p-1 text-zinc-400 transition-colors hover:bg-white/5 hover:text-zinc-100"
              >
                <RotateCcw className="h-3 w-3" aria-hidden />
              </button>
            </div>
            <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
            <button
              type="button"
              onClick={() => onSetTurntable(!turntable)}
              aria-pressed={turntable}
              title={turntable ? "Stop turntable spin (Space)" : "Spin model slowly (Space)"}
              className={cn(
                "inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[9px] font-medium uppercase tracking-[0.1em] transition-colors",
                turntable
                  ? "bg-acid-400/15 text-acid-300"
                  : "text-zinc-400 hover:bg-white/5 hover:text-zinc-100",
              )}
            >
              <RotateCw className={cn("h-3 w-3", turntable && "animate-spin")} aria-hidden />
              {stageExpanded ? <span>Spin</span> : null}
            </button>
            <button
              type="button"
              onClick={onRotateYaw90}
              title="Rotate model 90° (for sideways exports)"
              className="rounded-full px-1.5 py-0.5 font-mono text-[9px] text-zinc-400 transition-colors hover:bg-white/5 hover:text-zinc-100"
            >
              90°
            </button>
            {hasAuxMaps ? (
              <button
                type="button"
                onClick={() => onSetPbrMaps(!pbrMaps)}
                aria-pressed={pbrMaps}
                title={
                  pbrMaps
                    ? "Disable LightMap / MaterialMap surface shading (M)"
                    : "Enable LightMap / MaterialMap surface shading (M)"
                }
                className={cn(
                  "inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[9px] font-medium uppercase tracking-[0.1em] transition-colors",
                  pbrMaps
                    ? "bg-acid-400/15 text-acid-300"
                    : "text-zinc-500 hover:bg-white/5 hover:text-zinc-200",
                )}
              >
                <Sparkles className="h-3 w-3" aria-hidden />
                <span>Mat</span>
              </button>
            ) : null}
            <button
              type="button"
              onClick={() => onSetShowFloor(!showFloor)}
              aria-pressed={showFloor}
              title={
                showFloor
                  ? "Hide studio floor & contact shadow (G)"
                  : "Show studio floor & contact shadow (G)"
              }
              className={cn(
                "rounded-full p-1 transition-colors",
                showFloor
                  ? "bg-acid-400/15 text-acid-300"
                  : "text-zinc-500 hover:bg-white/5 hover:text-zinc-200",
              )}
            >
              <Layers className="h-3 w-3" aria-hidden />
            </button>
          </div>
        ) : null}

        {viewerMode === "3d" && mispairedParts.length > 0 ? (
          <p
            className="absolute bottom-14 right-3 z-10 max-w-[calc(100%-1.5rem)] rounded-md border border-amber-400/25 bg-ink-950/80 px-2 py-1 text-[10px] leading-relaxed text-amber-200/90 backdrop-blur"
            title={mispairedParts.join("\n")}
          >
            {`${mispairedParts.length} part${
              mispairedParts.length === 1 ? "" : "s"
            } does not match its index buffer.`}
          </p>
        ) : null}

        {viewerMode === "3d" && undecodedTextures.length > 0 ? (
          <p
            className="absolute bottom-14 left-3 z-10 max-w-[calc(100%-1.5rem)] rounded-md border border-amber-400/25 bg-ink-950/80 px-2 py-1 text-[10px] leading-relaxed text-amber-200/90 backdrop-blur"
            title={undecodedTextures.join("\n")}
          >
            {`${undecodedTextures.length} texture${
              undecodedTextures.length === 1 ? "" : "s"
            } could not be decoded and ${
              undecodedTextures.length === 1 ? "is" : "are"
            } shown untextured.`}
          </p>
        ) : null}

        {stageExpanded ? null : (
          <div className="absolute left-3 top-3 z-10 inline-flex rounded-full border border-white/10 bg-ink-950/75 p-0.5 backdrop-blur">
            <ViewerTab
              active={viewerMode === "image"}
              onClick={() => onViewerModeChange("image")}
            >
              <ImageIcon className="h-3 w-3" aria-hidden />
              Image
            </ViewerTab>
            <ViewerTab
              active={viewerMode === "3d"}
              onClick={() => onViewerModeChange("3d")}
            >
              <Box className="h-3 w-3" aria-hidden />
              3D
            </ViewerTab>
          </div>
        )}

        {viewerMode === "3d" && previewForMod ? (
          <div className="absolute right-3 top-3 z-10 flex items-center gap-1 rounded-full border border-white/10 bg-ink-950/75 p-1 backdrop-blur">
            {previewForMod.togglesApplied ? (
              <span
                className={cn(
                  "rounded-full px-2 py-1 font-mono text-[8px] uppercase tracking-[0.12em]",
                  togglesDirty
                    ? "bg-amber-400/15 text-amber-200"
                    : "bg-acid-400/15 text-acid-300",
                )}
                title={
                  togglesDirty
                    ? "Rendered with staged toggle values that the game does not load yet; press Save to write them"
                    : togglesOverridden
                      ? "Rendered with toggle values saved for this mod"
                      : "Rendered with the in-game toggle state (d3dx_user.ini and INI defaults)"
                }
              >
                {togglesDirty ? "unsaved" : togglesOverridden ? "custom" : "in-game"}
              </span>
            ) : null}
            {partsWithoutDiffuse > 0 ? (
              <span
                className="rounded-full bg-amber-400/15 px-2 py-1 font-mono text-[8px] uppercase tracking-[0.12em] text-amber-200"
                title={`${partsWithoutDiffuse} of ${previewForMod.parts.length} part${
                  previewForMod.parts.length === 1 ? "" : "s"
                } ship no colour map in this mod. The game's own textures are not readable, so ${
                  partsWithoutDiffuse === 1 ? "it is" : "they are"
                } drawn in the neutral material.`}
              >
                {partsWithoutDiffuse} no diffuse
              </span>
            ) : null}
            {previewForMod.togglesApplied || partsWithoutDiffuse > 0 ? (
              <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
            ) : null}
            <StageToggle
              active={outline && !wireframe}
              label="Outline"
              title={
                wireframe
                  ? "The ink outline is hidden while Wire is on"
                  : outline
                    ? "Hide the ink outline (O)"
                    : "Show the ink outline (O)"
              }
              onClick={() => onSetOutline(!outline)}
            />
            <StageToggle
              active={wireframe}
              label="Wire"
              title="Show part wireframes (W)"
              onClick={() => onSetWireframe(!wireframe)}
            />
            <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
            {hasPreviewParts ? (
              <IconButton
                label="Use current 3D view as mod thumbnail"
                onClick={onCaptureSnapshot}
                disabled={capturingSnapshot}
              >
                {capturingSnapshot ? (
                  <Loader2 className="h-3 w-3 animate-spin text-acid-400" aria-hidden />
                ) : (
                  <Camera className="h-3 w-3" aria-hidden />
                )}
              </IconButton>
            ) : null}
            <IconButton label="Rebuild 3D preview" onClick={onReloadPreview}>
              <RefreshCw className="h-3 w-3" aria-hidden />
            </IconButton>
            {hasPreviewParts ? (
              <IconButton
                label={
                  stageExpanded
                    ? "Restore the preview into the panel (F)"
                    : "Expand the 3D preview to the whole window (F)"
                }
                onClick={onToggleExpanded}
              >
                {stageExpanded ? (
                  <Minimize2 className="h-3 w-3" aria-hidden />
                ) : (
                  <Maximize2 className="h-3 w-3" aria-hidden />
                )}
              </IconButton>
            ) : null}
          </div>
        ) : null}

        {viewerMode === "image" && images.length > 1 ? (
          <>
            <CarouselButton
              side="left"
              label="Previous image"
              onClick={() =>
                onActiveImageChange((current) =>
                  current === 0 ? images.length - 1 : current - 1,
                )
              }
            />
            <CarouselButton
              side="right"
              label="Next image"
              onClick={() =>
                onActiveImageChange((current) =>
                  current === images.length - 1 ? 0 : current + 1,
                )
              }
            />
            <span className="absolute bottom-2 right-2 rounded-full border border-white/10 bg-ink-950/70 px-2 py-0.5 font-mono text-[10px] text-zinc-300 backdrop-blur">
              {activeImage + 1} / {images.length}
            </span>
          </>
        ) : null}
      </div>

      {viewerMode === "image" && images.length > 1 ? (
        <div className="flex gap-2 overflow-x-auto border-b border-ink-800/80 px-6 py-3">
          {images.map((image, index) => (
            <button
              key={image}
              type="button"
              onClick={() => onActiveImageChange(index)}
              aria-label={`Show image ${index + 1}`}
              aria-pressed={index === activeImage}
              className={cn(
                "h-12 w-20 shrink-0 overflow-hidden rounded-lg border transition-colors",
                index === activeImage
                  ? "border-acid-400"
                  : "border-ink-700 hover:border-ink-500",
              )}
            >
              {brokenImages[image] ? (
                <span className="flex h-full w-full items-center justify-center bg-ink-850 text-zinc-700">
                  <ImageIcon className="h-4 w-4" aria-hidden />
                </span>
              ) : (
                <img
                  src={image}
                  alt=""
                  loading="lazy"
                  className={cn(
                    "h-full w-full object-cover",
                    blurPreviews && "scale-110 blur-md",
                  )}
                  onError={() => onMarkBrokenImage(image)}
                />
              )}
            </button>
          ))}
        </div>
      ) : null}

      {viewerMode === "3d" && previewForMod && previewFailure ? (
        <p className="border-b border-ink-800/80 px-6 py-1.5 text-[10px] text-red-400">
          {previewFailure}
        </p>
      ) : null}

      {viewerMode === "3d" && previewForMod ? (
        <PreviewTogglePanel
          preview={previewForMod}
          stageExpanded={stageExpanded}
          railCollapsed={railCollapsed}
          onRailCollapsedChange={onRailCollapsedChange}
          toggleSearch={toggleSearch}
          onToggleSearchChange={onToggleSearchChange}
          filteredToggles={filteredToggles}
          toggleValues={toggleValues}
          savedValues={savedValues}
          hiddenParts={hiddenParts}
          previewBusy={previewBusy}
          toggleActions={toggleActions}
          onSelectToggle={onSelectToggle}
          onTogglePart={onTogglePart}
          onSoloPart={onSoloPart}
          onShowAllParts={onShowAllParts}
        />
      ) : null}

      {viewerMode === "3d" &&
      previewForMod &&
      !stageExpanded &&
      previewForMod.parts.length > 1 ? (
        <div className="flex flex-wrap items-center gap-1.5 border-b border-ink-800/80 px-6 py-2.5">
          <span
            className="mr-1 text-[10px] uppercase tracking-[0.14em] text-zinc-600"
            title="Click a part chip to toggle · Alt+click to solo"
          >
            Parts
          </span>
          <PartChips
            parts={previewForMod.parts}
            hiddenParts={hiddenParts}
            onToggle={onTogglePart}
            onSolo={onSoloPart}
          />
          {hiddenParts.length > 0 ? (
            <button
              type="button"
              onClick={onShowAllParts}
              className="ml-auto text-[10px] uppercase tracking-[0.12em] text-acid-300 hover:text-acid-200"
            >
              Show all
            </button>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
