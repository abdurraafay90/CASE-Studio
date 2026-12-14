import React, { useEffect, useMemo, useState } from "react";
import {
  SlidersHorizontal,
  Wrench,
  ChevronRight,
  ChevronDown,
  Sparkles,
  Brain,
  RotateCcw,
  FileText,
  Cpu,
  Plus,
} from "lucide-react";
import type {
  LoadedModelInfo,
  ModelParameters,
  ModelRecord,
  PresetRecord,
} from "@/lib/api";
import { formatBytes, formatContextLength } from "@/lib/format";
import {
  GlassButton,
  GlassCard,
  GlassTabs,
} from "@/components/liquid-glass";
import { GlassSelect } from "@/components/liquid-glass/glass-select";
import { RangeSlider } from "@/components/liquid-glass/controls/RangeSlider";
import { CapabilityPill } from "@/components/CapabilityPills";

interface RightInspectorProps {
  open: boolean;
  chatId: string | null;
  models: ModelRecord[];
  presets: PresetRecord[];
  selectedModelId: string;
  activeModel: LoadedModelInfo | null;
  params: ModelParameters;
  systemPrompt: string;
  onSelectModel: (id: string) => void;
  onChangeParams: (next: ModelParameters) => void;
  onChangeSystemPrompt: (next: string) => void;
  onOpenSavePreset: (baseModelId?: string) => void;
}

const CONTEXT_OPTIONS = [
  { value: "", label: "Model default" },
  { value: "2048", label: "2,048 tokens" },
  { value: "4096", label: "4,096 tokens" },
  { value: "8192", label: "8,192 tokens" },
  { value: "16384", label: "16,384 tokens" },
  { value: "32768", label: "32,768 tokens" },
];

export const RightInspector: React.FC<RightInspectorProps> = ({
  open,
  chatId,
  models,
  presets,
  selectedModelId,
  activeModel,
  params,
  systemPrompt,
  onSelectModel,
  onChangeParams,
  onChangeSystemPrompt,
  onOpenSavePreset,
}) => {
  const [tab, setTab] = useState<"params" | "tools">("params");
  const [systemOpen, setSystemOpen] = useState(true);
  const [samplingOpen, setSamplingOpen] = useState(true);
  const [reasoningOpen, setReasoningOpen] = useState(false);
  const [notesOpen, setNotesOpen] = useState(false);
  const [notes, setNotes] = useState("");

  // Load/save per-chat conversation notes locally (LM Studio "Conversation Notes")
  const notesKey = `case.chatNotes.${chatId || "draft"}`;
  useEffect(() => {
    try {
      setNotes(localStorage.getItem(notesKey) || "");
    } catch {
      setNotes("");
    }
  }, [notesKey]);

  const handleNotesChange = (val: string) => {
    setNotes(val);
    try {
      localStorage.setItem(notesKey, val);
    } catch {
      // ignore storage errors
    }
  };

  const selectedPreset = useMemo(
    () => presets.find((p) => p.id === selectedModelId) ?? null,
    [presets, selectedModelId]
  );

  const resolvedBaseModel = useMemo(() => {
    if (selectedPreset) {
      return models.find((m) => m.id === selectedPreset.base_model_id) ?? null;
    }
    return models.find((m) => m.id === selectedModelId) ?? null;
  }, [models, selectedPreset, selectedModelId]);

  const presetOptions = useMemo(() => {
    const opts = [{ value: "__none__", label: "No Preset (Base Model)" }];
    for (const p of presets) {
      opts.push({ value: p.id, label: p.id });
    }
    return opts;
  }, [presets]);

  const hasCustomParams =
    params.temperature != null ||
    params.top_p != null ||
    params.repeat_penalty != null ||
    params.num_ctx != null ||
    systemPrompt.trim().length > 0;

  if (!open) return null;

  return (
    <aside className="relative w-[276px] xl:w-[308px] shrink-0 h-full studio-pane border-l border-[var(--border-hairline)] flex flex-col select-none z-20 overflow-hidden">
      {/* Subtle refractive color orbs behind inspector controls */}
      <div
        aria-hidden
        className="pointer-events-none absolute -top-20 -right-16 h-56 w-56 rounded-full opacity-35 dark:opacity-25"
        style={{
          background:
            "radial-gradient(circle, rgba(99, 102, 241, 0.45) 0%, rgba(168, 85, 247, 0.18) 55%, transparent 75%)",
        }}
      />

      {/* Top LM Studio Segmented Tabs (Tools/Context vs Model Parameters) */}
      <div className="relative z-10 px-3 pt-2.5 pb-2 border-b border-[var(--border-hairline)] flex items-center justify-center">
        <GlassTabs
          aria-label="Inspector mode"
          size="sm"
          value={tab}
          onValueChange={(v) => setTab(v as "params" | "tools")}
          highlightClassName="bg-indigo-500 text-white dark:bg-indigo-500"
          className="w-full"
          options={[
            {
              value: "tools",
              label: "Context",
              icon: <Wrench size={13} />,
            },
            {
              value: "params",
              label: "Parameters",
              icon: <SlidersHorizontal size={13} />,
            },
          ]}
        />
      </div>

      {/* Scrollable Inspector Body */}
      <div className="relative z-10 flex-1 min-h-0 overflow-y-auto px-3.5 py-3.5 space-y-4">
        {tab === "params" ? (
          <>
            {/* Section Title + Reset */}
            <div className="flex items-center justify-between">
              <h2 className="text-[13px] font-semibold tracking-tight text-[var(--text-primary)]">
                Model Parameters
              </h2>
              {hasCustomParams && (
                <button
                  type="button"
                  onClick={() => {
                    onChangeParams({});
                    onChangeSystemPrompt("");
                  }}
                  className="inline-flex items-center gap-1 text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] transition-colors"
                >
                  <RotateCcw size={11} />
                  Reset
                </button>
              )}
            </div>

            {/* Preset Block (LM Studio style) */}
            <div className="space-y-2.5 pb-3 border-b border-[var(--border-hairline)]">
              <GlassSelect
                label={
                  <span className="inline-flex items-center gap-1.5 text-[12px] text-[var(--text-secondary)]">
                    <Sparkles size={12} className="text-indigo-400" />
                    Preset
                  </span>
                }
                placeholder="Select a Preset…"
                value={selectedPreset ? selectedPreset.id : "__none__"}
                onValueChange={(val) => {
                  if (!val || val === "__none__") {
                    if (selectedPreset) {
                      onSelectModel(selectedPreset.base_model_id);
                    }
                    return;
                  }
                  onSelectModel(val);
                  const chosen = presets.find((p) => p.id === val);
                  if (chosen) {
                    onChangeParams(chosen.parameters ?? {});
                    onChangeSystemPrompt(chosen.system_prompt ?? "");
                  }
                }}
                options={presetOptions}
                className="w-full"
              />

              <GlassButton
                size="sm"
                material="tinted"
                onClick={() =>
                  onOpenSavePreset(resolvedBaseModel?.id || selectedModelId || undefined)
                }
                icon={<Plus size={13} />}
                iconPosition="start"
                className="w-full bg-white/10 text-[var(--text-primary)] dark:bg-white/10 dark:text-white border border-black/10 dark:border-white/12"
              >
                Save Preset As…
              </GlassButton>
            </div>

            {/* System Prompt Collapsible Section */}
            <div className="border-b border-[var(--border-hairline)] pb-3">
              <button
                type="button"
                onClick={() => setSystemOpen((v) => !v)}
                className="w-full flex items-center justify-between py-1 text-[12.5px] font-medium text-[var(--text-primary)] hover:text-indigo-400 transition-colors"
              >
                <span className="flex items-center gap-2">
                  <FileText size={13} className="text-[var(--text-muted)]" />
                  System Prompt
                  {systemPrompt.trim().length > 0 && (
                    <span className="h-1.5 w-1.5 rounded-full bg-indigo-400" />
                  )}
                </span>
                {systemOpen ? (
                  <ChevronDown size={14} className="text-[var(--text-faint)]" />
                ) : (
                  <ChevronRight size={14} className="text-[var(--text-faint)]" />
                )}
              </button>

              {systemOpen && (
                <div className="mt-2">
                  <textarea
                    rows={3}
                    value={systemPrompt}
                    onChange={(e) => onChangeSystemPrompt(e.target.value)}
                    placeholder="Optional instruction that guides the assistant's tone, role, or rules…"
                    className="w-full p-2.5 rounded-xl bg-[var(--bg-canvas)]/70 border border-[var(--border-hairline)] focus:border-[var(--accent)] text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none resize-y min-h-[76px]"
                  />
                </div>
              )}
            </div>

            {/* Sampling Parameters (WebGL2 Liquid Glass RangeSliders) */}
            <div className="border-b border-[var(--border-hairline)] pb-3">
              <button
                type="button"
                onClick={() => setSamplingOpen((v) => !v)}
                className="w-full flex items-center justify-between py-1 text-[12.5px] font-medium text-[var(--text-primary)] hover:text-indigo-400 transition-colors"
              >
                <span className="flex items-center gap-2">
                  <SlidersHorizontal size={13} className="text-[var(--text-muted)]" />
                  Sampling & Context
                </span>
                {samplingOpen ? (
                  <ChevronDown size={14} className="text-[var(--text-faint)]" />
                ) : (
                  <ChevronRight size={14} className="text-[var(--text-faint)]" />
                )}
              </button>

              {samplingOpen && (
                <div className="mt-3 space-y-4">
                  <div className="space-y-0.5">
                    <div className="flex items-center justify-between text-[12px]">
                      <span className="font-medium text-[var(--text-secondary)]">
                        Temperature
                      </span>
                      <span className="font-mono text-[11.5px] text-[var(--text-primary)]">
                        {(params.temperature ?? 0.7).toFixed(2)}
                      </span>
                    </div>
                    <RangeSlider
                      label=""
                      showValue={false}
                      min={0}
                      max={1.5}
                      step={0.05}
                      size="sm"
                      color="#5B6CF9"
                      value={params.temperature ?? 0.7}
                      onChange={(val) =>
                        onChangeParams({
                          ...params,
                          temperature: Number(val.toFixed(2)),
                        })
                      }
                    />
                  </div>

                  <div className="space-y-0.5">
                    <div className="flex items-center justify-between text-[12px]">
                      <span className="font-medium text-[var(--text-secondary)]">
                        Top P
                      </span>
                      <span className="font-mono text-[11.5px] text-[var(--text-primary)]">
                        {(params.top_p ?? 0.95).toFixed(2)}
                      </span>
                    </div>
                    <RangeSlider
                      label=""
                      showValue={false}
                      min={0.1}
                      max={1.0}
                      step={0.05}
                      size="sm"
                      color="#7C3AED"
                      value={params.top_p ?? 0.95}
                      onChange={(val) =>
                        onChangeParams({
                          ...params,
                          top_p: Number(val.toFixed(2)),
                        })
                      }
                    />
                  </div>

                  <div className="space-y-0.5">
                    <div className="flex items-center justify-between text-[12px]">
                      <span className="font-medium text-[var(--text-secondary)]">
                        Repeat Penalty
                      </span>
                      <span className="font-mono text-[11.5px] text-[var(--text-primary)]">
                        {(params.repeat_penalty ?? 1.1).toFixed(2)}
                      </span>
                    </div>
                    <RangeSlider
                      label=""
                      showValue={false}
                      min={0.8}
                      max={1.6}
                      step={0.05}
                      size="sm"
                      color="#0EA5E9"
                      value={params.repeat_penalty ?? 1.1}
                      onChange={(val) =>
                        onChangeParams({
                          ...params,
                          repeat_penalty: Number(val.toFixed(2)),
                        })
                      }
                    />
                  </div>

                  <div className="space-y-1.5 pt-1">
                    <label className="block text-[12px] font-medium text-[var(--text-secondary)]">
                      Context Length
                    </label>
                    <select
                      value={params.num_ctx != null ? String(params.num_ctx) : ""}
                      onChange={(e) =>
                        onChangeParams({
                          ...params,
                          num_ctx: e.target.value ? Number(e.target.value) : undefined,
                        })
                      }
                      className="w-full h-9 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] focus:border-[var(--accent)] font-mono text-[12px] text-[var(--text-primary)] outline-none"
                    >
                      {CONTEXT_OPTIONS.map((opt) => (
                        <option key={opt.value} value={opt.value}>
                          {opt.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
              )}
            </div>

            {/* Reasoning & Capabilities Collapsible Section */}
            <div>
              <button
                type="button"
                onClick={() => setReasoningOpen((v) => !v)}
                className="w-full flex items-center justify-between py-1 text-[12.5px] font-medium text-[var(--text-primary)] hover:text-indigo-400 transition-colors"
              >
                <span className="flex items-center gap-2">
                  <Brain size={13} className="text-[var(--text-muted)]" />
                  Reasoning & Capabilities
                </span>
                {reasoningOpen ? (
                  <ChevronDown size={14} className="text-[var(--text-faint)]" />
                ) : (
                  <ChevronRight size={14} className="text-[var(--text-faint)]" />
                )}
              </button>

              {reasoningOpen && (
                <div className="mt-2.5 space-y-2.5 text-[12px] text-[var(--text-muted)]">
                  {resolvedBaseModel ? (
                    <>
                      <div className="flex flex-wrap gap-1.5">
                        {resolvedBaseModel.capabilities.length > 0 ? (
                          resolvedBaseModel.capabilities.map((cap) => (
                            <CapabilityPill key={cap} cap={cap} />
                          ))
                        ) : (
                          <span className="text-[11.5px] text-[var(--text-faint)]">
                            Standard chat model
                          </span>
                        )}
                      </div>
                      <p className="text-[11.5px] leading-relaxed">
                        {resolvedBaseModel.capabilities.includes("reasoning")
                          ? "Reasoning traces (<think> tokens) are captured automatically and rendered in collapsible glass blocks."
                          : "Switch to a reasoning-capable model (e.g. DeepSeek-R1, Qwen3) to inspect live chain-of-thought."}
                      </p>
                    </>
                  ) : (
                    <p className="text-[11.5px] text-[var(--text-faint)]">
                      Select a model to inspect its reasoning and multimodal capabilities.
                    </p>
                  )}
                </div>
              )}
            </div>
          </>
        ) : (
          /* Context & Runtime Tab */
          <div className="space-y-4">
            <h2 className="text-[13px] font-semibold tracking-tight text-[var(--text-primary)]">
              Active Model Context
            </h2>

            {/* Refractive GlassCard over a cleanly clipped luminous aura */}
            <div className="relative isolate rounded-2xl overflow-hidden">
              <div
                aria-hidden
                className="pointer-events-none absolute inset-0 -z-10"
                style={{
                  background:
                    "radial-gradient(circle at 12% 15%, rgba(99, 102, 241, 0.55), transparent 55%), radial-gradient(circle at 88% 85%, rgba(34, 211, 238, 0.45), transparent 55%)",
                }}
              />
              <GlassCard tint={0.68} className="rounded-2xl p-4 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider opacity-75">
                    <Cpu size={12} />
                    Runtime
                  </span>
                  <span
                    className={`px-2 py-0.5 rounded-full text-[10px] font-mono ${
                      activeModel
                        ? "bg-emerald-500/20 text-emerald-300"
                        : "bg-white/10 opacity-70"
                    }`}
                  >
                    {activeModel ? activeModel.backend.toUpperCase() : "Idle"}
                  </span>
                </div>

                <div className="text-[13px] font-semibold truncate">
                  {activeModel?.model_id ||
                    resolvedBaseModel?.display_name ||
                    "No model selected"}
                </div>

                <div className="grid grid-cols-2 gap-2 pt-1 text-[11px] font-mono opacity-80">
                  <div>
                    <div className="text-[10px] opacity-65">MEMORY</div>
                    <div>
                      {activeModel
                        ? formatBytes(activeModel.estimated_ram_bytes)
                        : resolvedBaseModel
                        ? formatBytes(resolvedBaseModel.file_size_bytes)
                        : "—"}
                    </div>
                  </div>
                  <div>
                    <div className="text-[10px] opacity-65">CONTEXT</div>
                    <div>
                      {activeModel
                        ? formatContextLength(activeModel.ctx_size)
                        : resolvedBaseModel?.context_length
                        ? formatContextLength(resolvedBaseModel.context_length)
                        : "Default"}
                    </div>
                  </div>
                </div>
              </GlassCard>
            </div>

            {resolvedBaseModel && (
              <div className="rounded-2xl studio-card p-3.5 space-y-2 text-[12px]">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                  Model Metadata
                </div>
                <div className="flex justify-between gap-2">
                  <span className="text-[var(--text-muted)]">Architecture</span>
                  <span className="font-mono text-[var(--text-primary)]">
                    {resolvedBaseModel.architecture || "GGUF"}
                  </span>
                </div>
                <div className="flex justify-between gap-2">
                  <span className="text-[var(--text-muted)]">Quantization</span>
                  <span className="font-mono text-[var(--text-primary)]">
                    {resolvedBaseModel.quantization || "—"}
                  </span>
                </div>
                <div className="flex justify-between gap-2">
                  <span className="text-[var(--text-muted)]">Disk Size</span>
                  <span className="font-mono text-[var(--text-primary)]">
                    {formatBytes(resolvedBaseModel.file_size_bytes)}
                  </span>
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      {/* Bottom Docked "Conversation Notes" (exact LM Studio bottom-right drawer) */}
      <div className="relative z-10 border-t border-[var(--border-hairline)] px-3.5 py-2.5 bg-black/10 dark:bg-black/20">
        <button
          type="button"
          onClick={() => setNotesOpen((v) => !v)}
          className="w-full flex items-center justify-between text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
        >
          <span className="flex items-center gap-2">
            <FileText size={13} className="text-[var(--text-muted)]" />
            Conversation Notes
            {notes.trim().length > 0 && (
              <span className="h-1.5 w-1.5 rounded-full bg-indigo-400" />
            )}
          </span>
          {notesOpen ? (
            <ChevronDown size={13} className="text-[var(--text-faint)]" />
          ) : (
            <ChevronRight size={13} className="text-[var(--text-faint)]" />
          )}
        </button>

        {notesOpen && (
          <textarea
            rows={3}
            value={notes}
            onChange={(e) => handleNotesChange(e.target.value)}
            placeholder="Scratchpad notes for this chat (stored locally)…"
            className="mt-2 w-full p-2 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] focus:border-[var(--accent)] text-[12px] text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none resize-none"
          />
        )}
      </div>
    </aside>
  );
};
