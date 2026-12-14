import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUp,
  Square,
  Plus,
  Wrench,
  ChevronDown,
  X,
  Eye,
  Brain,
  Sparkles,
  Box,
  Compass,
} from "lucide-react";
import type { ModelRecord, PresetRecord } from "@/lib/api";
import { GlassButton } from "@/components/liquid-glass";

export interface AttachedImage {
  id: string;
  dataUrl: string;
  name: string;
}

interface ComposerProps {
  models: ModelRecord[];
  presets: PresetRecord[];
  selectedModelId: string;
  onSelectModel: (id: string) => void;
  onOpenDiscover: () => void;
  inspectorOpen: boolean;
  onToggleInspector: () => void;
  isStreaming: boolean;
  disabled?: boolean;
  onSend: (content: string, images: string[]) => void;
  onStop: () => void;
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

export const Composer: React.FC<ComposerProps> = ({
  models,
  presets,
  selectedModelId,
  onSelectModel,
  onOpenDiscover,
  inspectorOpen,
  onToggleInspector,
  isStreaming,
  disabled = false,
  onSend,
  onStop,
}) => {
  const [text, setText] = useState("");
  const [images, setImages] = useState<AttachedImage[]>([]);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [dragActive, setDragActive] = useState(false);

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const menuContainerRef = useRef<HTMLDivElement>(null);

  const resolvedCapabilities = useMemo(() => {
    const preset = presets.find((p) => p.id === selectedModelId);
    const base = preset
      ? models.find((m) => m.id === preset.base_model_id)
      : models.find((m) => m.id === selectedModelId);
    return {
      isPreset: Boolean(preset),
      label: preset
        ? preset.id
        : base?.display_name || selectedModelId || "Pick a model",
      hasModel: Boolean(selectedModelId),
      supportsVision:
        Boolean(base?.mmproj_path) ||
        Boolean(base?.capabilities?.includes("vision")),
      supportsReasoning: Boolean(base?.capabilities?.includes("reasoning")),
    };
  }, [models, presets, selectedModelId]);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
  }, [text]);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        menuContainerRef.current &&
        !menuContainerRef.current.contains(target)
      ) {
        setModelMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocClick);
    return () => document.removeEventListener("mousedown", onDocClick);
  }, []);

  const addImageFiles = async (files: FileList | File[]) => {
    const accepted = Array.from(files).filter((f) =>
      f.type.startsWith("image/")
    );
    if (accepted.length === 0) return;
    const loaded: AttachedImage[] = [];
    for (const file of accepted.slice(0, 4)) {
      const dataUrl = await readFileAsDataUrl(file);
      loaded.push({
        id: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
        dataUrl,
        name: file.name || "image.png",
      });
    }
    setImages((prev) => [...prev, ...loaded].slice(0, 4));
  };

  const handlePaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    if (!resolvedCapabilities.supportsVision) return;
    const items = e.clipboardData?.items;
    if (!items) return;
    const imageFiles: File[] = [];
    for (const item of Array.from(items)) {
      if (item.kind === "file" && item.type.startsWith("image/")) {
        const f = item.getAsFile();
        if (f) imageFiles.push(f);
      }
    }
    if (imageFiles.length > 0) {
      e.preventDefault();
      void addImageFiles(imageFiles);
    }
  };

  const handleDrop = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setDragActive(false);
    if (!resolvedCapabilities.supportsVision) return;
    if (e.dataTransfer?.files?.length) {
      void addImageFiles(e.dataTransfer.files);
    }
  };

  const handleSubmit = () => {
    if (isStreaming) {
      onStop();
      return;
    }
    const trimmed = text.trim();
    if ((!trimmed && images.length === 0) || !selectedModelId || disabled)
      return;
    onSend(
      trimmed,
      images.map((i) => i.dataUrl)
    );
    setText("");
    setImages([]);
  };

  const canSend =
    isStreaming ||
    ((text.trim().length > 0 || images.length > 0) &&
      Boolean(selectedModelId) &&
      !disabled);

  return (
    <div
      onDragOver={(e) => {
        if (!resolvedCapabilities.supportsVision) return;
        e.preventDefault();
        setDragActive(true);
      }}
      onDragLeave={() => setDragActive(false)}
      onDrop={handleDrop}
      className={`relative rounded-2xl studio-composer border transition-colors ${
        dragActive
          ? "border-indigo-400 bg-indigo-500/10"
          : "border-[var(--border-strong)]/80 focus-within:border-indigo-400/60"
      }`}
    >
      {/* Vision image attachment preview strip */}
      {images.length > 0 && (
        <div className="flex flex-wrap gap-2 px-4 pt-3">
          {images.map((img) => (
            <div
              key={img.id}
              className="relative group h-14 w-14 rounded-xl overflow-hidden border border-[var(--border-hairline)]"
            >
              <img
                src={img.dataUrl}
                alt={img.name}
                className="h-full w-full object-cover"
              />
              <button
                type="button"
                onClick={() =>
                  setImages((prev) => prev.filter((item) => item.id !== img.id))
                }
                className="absolute top-0.5 right-0.5 h-4 w-4 rounded-full bg-black/75 text-white flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity"
              >
                <X size={10} />
              </button>
            </div>
          ))}
        </div>
      )}

      {/* Main textarea (LM Studio prompt feel) */}
      <textarea
        ref={textareaRef}
        rows={1}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onPaste={handlePaste}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            handleSubmit();
          }
        }}
        placeholder={
          selectedModelId
            ? resolvedCapabilities.supportsVision
              ? "Send a message to the model or drop an image…"
              : "Send a message to the model…"
            : "Pick or install a model to start chatting…"
        }
        className="w-full resize-none bg-transparent px-4 pt-3.5 pb-2 text-[14px] text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none max-h-[180px]"
      />

      {/* Bottom control row — consistent 32px (`sm`) Liquid Glass controls with >=8px gaps */}
      <div className="px-3 pb-3 pt-1 flex items-center justify-between gap-2">
        {/* Left: LM Studio-style "Pick a model (Ctrl+K)" Liquid Glass trigger */}
        <div className="relative" ref={menuContainerRef}>
          <GlassButton
            size="sm"
            material="clear"
            tint={0.4}
            onClick={() => setModelMenuOpen((v) => !v)}
            className="max-w-[270px] text-[12px]"
          >
            <span className="flex items-center gap-1.5 min-w-0">
              {resolvedCapabilities.isPreset ? (
                <Sparkles size={12} className="text-indigo-400 shrink-0" />
              ) : (
                <Box size={12} className="opacity-70 shrink-0" />
              )}
              <span className="truncate font-medium">
                {resolvedCapabilities.hasModel
                  ? resolvedCapabilities.label
                  : "Pick a model"}
              </span>
              {!resolvedCapabilities.hasModel && (
                <span className="font-mono text-[10.5px] opacity-55">
                  (Ctrl+K)
                </span>
              )}
              {resolvedCapabilities.supportsVision && (
                <Eye size={11} className="opacity-70 shrink-0" />
              )}
              {resolvedCapabilities.supportsReasoning && (
                <Brain size={11} className="text-indigo-400 shrink-0" />
              )}
              <ChevronDown size={12} className="opacity-60 shrink-0" />
            </span>
          </GlassButton>

          {modelMenuOpen && (
            <div
              className="absolute bottom-10 left-0 w-[308px] rounded-2xl studio-card p-1.5 z-40"
              style={{ boxShadow: "var(--shadow-floating)" }}
            >
              <div className="max-h-[260px] overflow-y-auto space-y-0.5">
                {presets.length > 0 && (
                  <>
                    <div className="px-2.5 pt-1 pb-0.5 text-[10px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                      Custom Presets
                    </div>
                    {presets.map((p) => (
                      <button
                        key={p.id}
                        type="button"
                        onClick={() => {
                          onSelectModel(p.id);
                          setModelMenuOpen(false);
                        }}
                        className={`w-full px-2.5 py-1.5 rounded-xl text-left flex items-center justify-between gap-2 text-[12.5px] transition-colors ${
                          selectedModelId === p.id
                            ? "bg-[var(--bg-active)] text-[var(--text-primary)]"
                            : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                        }`}
                      >
                        <span className="flex items-center gap-1.5 truncate">
                          <Sparkles
                            size={12}
                            className="text-indigo-400 shrink-0"
                          />
                          <span className="truncate">{p.id}</span>
                        </span>
                        <span className="font-mono text-[10px] text-[var(--text-faint)] truncate max-w-[90px]">
                          {p.base_model_id}
                        </span>
                      </button>
                    ))}
                  </>
                )}

                {models.length > 0 ? (
                  <>
                    <div className="px-2.5 pt-1.5 pb-0.5 text-[10px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                      Installed Models
                    </div>
                    {models.map((m) => (
                      <button
                        key={m.id}
                        type="button"
                        onClick={() => {
                          onSelectModel(m.id);
                          setModelMenuOpen(false);
                        }}
                        className={`w-full px-2.5 py-1.5 rounded-xl text-left flex items-center justify-between gap-2 text-[12.5px] transition-colors ${
                          selectedModelId === m.id
                            ? "bg-[var(--bg-active)] text-[var(--text-primary)]"
                            : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                        }`}
                      >
                        <span className="truncate font-medium">
                          {m.display_name || m.id}
                        </span>
                        <span className="flex items-center gap-1 shrink-0 font-mono text-[10px] text-[var(--text-faint)]">
                          {m.capabilities.includes("vision") && <Eye size={10} />}
                          {m.capabilities.includes("reasoning") && (
                            <Brain size={10} />
                          )}
                          {m.quantization || ""}
                        </span>
                      </button>
                    ))}
                  </>
                ) : (
                  <div className="px-3 py-4 text-center text-[12px] text-[var(--text-muted)]">
                    No models installed yet.
                  </div>
                )}
              </div>

              <div className="mt-1 pt-1 border-t border-[var(--border-hairline)]">
                <button
                  type="button"
                  onClick={() => {
                    setModelMenuOpen(false);
                    onOpenDiscover();
                  }}
                  className="w-full px-2.5 py-1.5 rounded-xl text-[12px] text-indigo-400 hover:bg-indigo-500/12 flex items-center gap-1.5 transition-colors"
                >
                  <Compass size={12} />
                  Browse & pull models…
                </button>
              </div>
            </div>
          )}
        </div>

        {/* Right: Attach (+) + Inspector Wrench + Send/Stop Liquid Glass buttons (8px gap!) */}
        <div className="flex items-center gap-2 shrink-0">
          {resolvedCapabilities.supportsVision && (
            <>
              <input
                ref={fileInputRef}
                type="file"
                accept="image/*"
                multiple
                className="hidden"
                onChange={(e) => {
                  if (e.target.files) void addImageFiles(e.target.files);
                  e.target.value = "";
                }}
              />
              <GlassButton
                size="sm"
                material="clear"
                tint={0.35}
                aria-label="Attach image"
                title="Attach image (or drag-drop / paste)"
                onClick={() => fileInputRef.current?.click()}
                className="w-8 !px-0"
              >
                <Plus size={14} />
              </GlassButton>
            </>
          )}

          <GlassButton
            size="sm"
            material="clear"
            tint={0.35}
            aria-label="Toggle parameters inspector"
            title={
              inspectorOpen
                ? "Hide model parameters panel"
                : "Show model parameters panel"
            }
            onClick={onToggleInspector}
            className="w-8 !px-0"
          >
            <Wrench
              size={13}
              className={inspectorOpen ? "text-indigo-400" : undefined}
            />
          </GlassButton>

          <GlassButton
            size="sm"
            material="tinted"
            disabled={!canSend}
            aria-label={isStreaming ? "Stop generation" : "Send message"}
            title={isStreaming ? "Stop generation" : "Send message (Enter)"}
            onClick={handleSubmit}
            className={`w-8 !px-0 ${
              isStreaming
                ? "bg-rose-600 text-white"
                : "bg-indigo-600 text-white"
            }`}
          >
            {isStreaming ? (
              <Square size={11} fill="currentColor" />
            ) : (
              <ArrowUp size={15} strokeWidth={2.2} />
            )}
          </GlassButton>
        </div>
      </div>
    </div>
  );
};
