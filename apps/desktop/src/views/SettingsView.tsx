import React, { useEffect, useRef, useState } from "react";
import {
  Sun,
  Moon,
  Cpu,
  HardDrive,
  Globe,
  KeyRound,
  FolderOpen,
  Copy,
  Check,
  RefreshCw,
  Loader2,
  Eye,
  EyeOff,
  AlertTriangle,
  Power,
  PanelLeftOpen,
  ShieldOff,
} from "lucide-react";
import type {
  AccelerationMode,
  AppConfig,
  AppConfigPatch,
  EngineInstallProgress,
  EngineStatus,
  HardwareProfile,
  SettingsResponse,
  ThemeMode,
} from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { isTauriEnv, pickDirectory, quitAppNative } from "@/lib/tauri";
import { GlassButton, GlassTabs } from "@/components/liquid-glass";
import { Switch } from "@/components/liquid-glass/controls/Switch";
import { toast } from "@/components/liquid-glass/glass-toast";

interface SettingsViewProps {
  sidebarOpen: boolean;
  onToggleSidebar: () => void;
  settings: SettingsResponse | null;
  hardware: HardwareProfile | null;
  engineStatus: EngineStatus | null;
  engineInstalling: boolean;
  engineProgress: EngineInstallProgress | null;
  onUpdateSettings: (patch: AppConfigPatch) => Promise<SettingsResponse | null>;
  onInstallOrUpdateEngine: (force: boolean) => void;
  focusOfflineSection?: number;
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  sidebarOpen,
  onToggleSidebar,
  settings,
  hardware,
  engineStatus,
  engineInstalling,
  engineProgress,
  onUpdateSettings,
  onInstallOrUpdateEngine,
  focusOfflineSection = 0,
}) => {
  const cfg: AppConfig | null = settings?.config ?? null;
  const offlineSectionRef = useRef<HTMLElement | null>(null);
  const [highlightOffline, setHighlightOffline] = useState(false);

  const [modelsDir, setModelsDir] = useState(cfg?.models_dir ?? "");
  const [portInput, setPortInput] = useState(String(cfg?.port ?? 11435));
  const [gpuLayers, setGpuLayers] = useState(String(cfg?.gpu_layers ?? -1));
  const [hfToken, setHfToken] = useState("");
  const [showToken, setShowToken] = useState(false);
  const [savingField, setSavingField] = useState<string | null>(null);
  const [restartRequired, setRestartRequired] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  useEffect(() => {
    if (!cfg) return;
    setModelsDir(cfg.models_dir);
    setPortInput(String(cfg.port));
    setGpuLayers(String(cfg.gpu_layers));
  }, [cfg]);

  useEffect(() => {
    if (focusOfflineSection <= 0) return;
    offlineSectionRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    setHighlightOffline(true);
    const timer = setTimeout(() => setHighlightOffline(false), 2200);
    return () => clearTimeout(timer);
  }, [focusOfflineSection]);

  const applyPatch = async (label: string, patch: AppConfigPatch) => {
    setSavingField(label);
    try {
      const res = await onUpdateSettings(patch);
      if (res?.restart_required) {
        setRestartRequired(true);
      }
      toast.success(`Saved ${label}`);
    } finally {
      setSavingField(null);
    }
  };

  const copyText = async (key: string, value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedKey(key);
      toast.success("Endpoint copied");
      setTimeout(() => setCopiedKey(null), 1500);
    } catch {
      // ignore
    }
  };

  if (!cfg) {
    return (
      <div className="flex-1 flex items-center justify-center text-[var(--text-muted)] text-[13px]">
        Loading settings…
      </div>
    );
  }

  const freeBytes =
    settings?.storage?.free_bytes ?? settings?.disk_free_bytes ?? null;
  const hasHfToken = Boolean(settings?.hf_token_configured || cfg.hf_token);
  const hostDisplay = cfg.host === "0.0.0.0" ? "127.0.0.1" : cfg.host;
  const openAiUrl = `http://${hostDisplay}:${cfg.port}/v1`;
  const ollamaUrl = `http://${hostDisplay}:${cfg.port}`;

  return (
    <div className="relative isolate flex-1 flex flex-col min-h-0 bg-[var(--bg-canvas)] overflow-hidden">
      {/* Subtle refractive backdrop aura */}
      <div aria-hidden className="pointer-events-none absolute inset-0 -z-10 overflow-hidden">
        <span
          className="absolute -top-24 right-1/3 h-64 w-96 rounded-full opacity-20 dark:opacity-16"
          style={{
            background:
              "radial-gradient(circle, rgba(91, 108, 249, 0.55) 0%, transparent 72%)",
          }}
        />
      </div>

      {/* Header Bar */}
      <div className="h-12 shrink-0 px-5 border-b border-[var(--border-hairline)] flex items-center gap-2.5 bg-[var(--bg-canvas)]/55 backdrop-blur-md">
        {!sidebarOpen && (
          <GlassButton
            size="sm"
            material="clear"
            tint={0.35}
            aria-label="Open sidebar"
            onClick={onToggleSidebar}
            className="w-8 !px-0"
          >
            <PanelLeftOpen size={14} />
          </GlassButton>
        )}
        <h1 className="text-[14px] font-semibold tracking-tight text-[var(--text-primary)]">
          Settings
        </h1>
      </div>

      <div className="flex-1 overflow-y-auto px-6 py-6">
        <div className="max-w-[800px] mx-auto space-y-6 pb-10">
          {/* Privacy & Offline Mode (Zero Internet Access) */}
          <section
            id="settings-offline-mode"
            ref={offlineSectionRef}
            className={`rounded-2xl studio-card overflow-hidden transition-all ${
              highlightOffline ? "ring-2 ring-indigo-500/80 border-indigo-400/60" : ""
            }`}
          >
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center justify-between gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
              <div className="flex items-center gap-2">
                <ShieldOff
                  size={14}
                  className={cfg.offline_mode ? "text-emerald-400" : "text-indigo-400"}
                />
                Privacy &amp; Offline Mode (Zero Internet Access)
              </div>
              <span
                className={`px-2 py-0.5 rounded-full font-mono text-[10.5px] ${
                  cfg.offline_mode
                    ? "bg-[var(--success-soft)] text-[var(--success)]"
                    : "bg-[var(--bg-canvas)] border border-[var(--border-hairline)] text-[var(--text-muted)]"
                }`}
              >
                {cfg.offline_mode ? "Air-Gapped · Zero Network" : "Internet Allowed"}
              </span>
            </div>
            <div className="px-5 py-4 flex items-center justify-between gap-4">
              <div className="space-y-1">
                <div className="text-[13px] font-medium text-[var(--text-primary)]">
                  Offline Mode (Block All Outbound Network Access)
                </div>
                <div className="text-[12px] text-[var(--text-muted)]">
                  Case sends zero telemetry. Turn this on to guarantee zero internet requests — immediately pauses active downloads and blocks Hugging Face searches, model pulls, engine updates, and remote URLs while keeping local chat &amp; inference working.
                </div>
              </div>
              <Switch
                label=""
                size="sm"
                color="#10B981"
                checked={Boolean(cfg.offline_mode)}
                onChange={(next) =>
                  void applyPatch("offline mode", { offline_mode: next })
                }
              />
            </div>
          </section>

          {/* General */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] text-[13px] font-semibold text-[var(--text-primary)]">
              General
            </div>
            <div className="divide-y divide-[var(--border-hairline)]">
              {/* Theme — Liquid Glass Tabs */}
              <div className="px-5 py-4 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    Appearance
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Obsidian Liquid Glass Dark or Frosted Light Mode.
                  </div>
                </div>
                <GlassTabs
                  aria-label="Theme mode"
                  size="sm"
                  value={cfg.theme}
                  onValueChange={(mode) =>
                    void applyPatch("theme", { theme: mode as ThemeMode })
                  }
                  options={[
                    { value: "dark", label: "Dark", icon: <Moon size={12} /> },
                    { value: "light", label: "Light", icon: <Sun size={12} /> },
                  ]}
                />
              </div>

              {/* Minimize to Tray — Liquid Glass Switch */}
              <div className="px-5 py-4 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    Minimize to System Tray on Close
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Keep the local API daemon & CLI active in the background when closing the window.
                  </div>
                </div>
                <Switch
                  label=""
                  size="sm"
                  color="#5B6CF9"
                  checked={cfg.minimize_to_tray}
                  onChange={(next) =>
                    void applyPatch("tray behavior", { minimize_to_tray: next })
                  }
                />
              </div>

              {isTauriEnv() && (
                <div className="px-5 py-3.5 flex items-center justify-between gap-4">
                  <div>
                    <div className="text-[13px] font-medium text-[var(--text-primary)]">
                      Quit Case & Local Daemon
                    </div>
                    <div className="text-[12px] text-[var(--text-muted)]">
                      Cleanly unload any active model and shut down the background server.
                    </div>
                  </div>
                  <GlassButton
                    size="sm"
                    material="tinted"
                    onClick={() => void quitAppNative()}
                    icon={<Power size={12} />}
                    iconPosition="start"
                    className="bg-rose-600 text-white"
                  >
                    Quit Case
                  </GlassButton>
                </div>
              )}
            </div>
          </section>

          {/* Inference & Hardware */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
              <Cpu size={14} className="text-indigo-400" />
              Inference & Hardware
            </div>

            {hardware && (
              <div className="px-5 py-3.5 bg-[var(--bg-canvas)]/55 border-b border-[var(--border-hairline)] grid grid-cols-1 sm:grid-cols-3 gap-3 text-[12px]">
                <div>
                  <div className="text-[10.5px] uppercase tracking-wider text-[var(--text-faint)]">
                    Processor
                  </div>
                  <div
                    className="font-mono text-[var(--text-primary)] truncate"
                    title={hardware.cpu_brand}
                  >
                    {hardware.cpu_brand}
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] font-mono">
                    {hardware.cpu_physical_cores}C / {hardware.cpu_logical_cores}T
                    {hardware.has_avx2 ? " · AVX2" : ""}
                  </div>
                </div>
                <div>
                  <div className="text-[10.5px] uppercase tracking-wider text-[var(--text-faint)]">
                    Memory
                  </div>
                  <div className="font-mono text-[var(--text-primary)]">
                    {formatBytes(hardware.total_ram_bytes)} RAM
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] font-mono">
                    {formatBytes(hardware.available_ram_bytes)} available
                  </div>
                </div>
                <div>
                  <div className="text-[10.5px] uppercase tracking-wider text-[var(--text-faint)]">
                    Detected GPU
                  </div>
                  <div className="font-mono text-[var(--text-primary)] truncate">
                    {hardware.gpus[0]?.name || "CPU Only"}
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] font-mono uppercase">
                    Recommended: {hardware.recommended_backend}
                  </div>
                </div>
              </div>
            )}

            <div className="divide-y divide-[var(--border-hairline)]">
              {/* Acceleration */}
              <div className="px-5 py-4 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    Compute Acceleration
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Auto selects GPU (Vulkan/CUDA/Metal) with automatic CPU fallback.
                  </div>
                </div>
                <GlassTabs
                  aria-label="Compute acceleration"
                  size="sm"
                  value={cfg.acceleration}
                  onValueChange={(mode) =>
                    void applyPatch("acceleration", {
                      acceleration: mode as AccelerationMode,
                    })
                  }
                  options={[
                    { value: "auto", label: "Auto" },
                    { value: "gpu", label: "GPU" },
                    { value: "cpu", label: "CPU" },
                  ]}
                />
              </div>

              {/* GPU Layers */}
              <div className="px-5 py-4 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    GPU Offload Layers
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Use <code className="font-mono">-1</code> to offload all layers automatically, or <code className="font-mono">0</code> for CPU only.
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  <input
                    type="number"
                    value={gpuLayers}
                    onChange={(e) => setGpuLayers(e.target.value)}
                    className="w-20 h-8 px-2.5 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] font-mono text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  />
                  <GlassButton
                    size="sm"
                    material="clear"
                    tint={0.35}
                    disabled={savingField === "gpu layers"}
                    onClick={() =>
                      void applyPatch("gpu layers", {
                        gpu_layers: Number(gpuLayers),
                      })
                    }
                  >
                    Apply
                  </GlassButton>
                </div>
              </div>

              {/* Default Context */}
              <div className="px-5 py-4 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    Default Context Length
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Maximum token context window allocated when loading a model.
                  </div>
                </div>
                <select
                  value={cfg.default_ctx_size}
                  onChange={(e) =>
                    void applyPatch("default context", {
                      default_ctx_size: Number(e.target.value),
                    })
                  }
                  className="h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] font-mono text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                >
                  <option value={2048}>2,048</option>
                  <option value={4096}>4,096</option>
                  <option value={8192}>8,192</option>
                  <option value={16384}>16,384</option>
                  <option value={32768}>32,768</option>
                </select>
              </div>

              {/* Keep-Alive Timeout */}
              <div className="px-5 py-4 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    Idle Keep-Alive Timeout
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Automatically unload inactive models to free system RAM.
                  </div>
                </div>
                <select
                  value={cfg.keep_alive_seconds}
                  onChange={(e) =>
                    void applyPatch("keep-alive", {
                      keep_alive_seconds: Number(e.target.value),
                    })
                  }
                  className="h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                >
                  <option value={0}>Unload immediately</option>
                  <option value={300}>5 minutes (default)</option>
                  <option value={900}>15 minutes</option>
                  <option value={1800}>30 minutes</option>
                  <option value={-1}>Never unload</option>
                </select>
              </div>
            </div>
          </section>

          {/* Storage & Engine */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
              <HardDrive size={14} className="text-indigo-400" />
              Storage & Inference Engine
            </div>

            <div className="divide-y divide-[var(--border-hairline)]">
              <div className="px-5 py-4 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <div className="text-[13px] font-medium text-[var(--text-primary)]">
                      Models Directory
                    </div>
                    <div className="text-[12px] text-[var(--text-muted)]">
                      Where downloaded <code className="font-mono">.gguf</code> weights are stored.
                    </div>
                  </div>
                  {freeBytes != null && freeBytes > 0 && (
                    <span className="font-mono text-[11.5px] text-[var(--text-muted)] px-2.5 py-0.5 rounded-full bg-[var(--bg-canvas)] border border-[var(--border-hairline)]">
                      {formatBytes(freeBytes)} free
                    </span>
                  )}
                </div>

                <div className="flex items-center gap-2">
                  <input
                    value={modelsDir}
                    onChange={(e) => setModelsDir(e.target.value)}
                    className="flex-1 h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] font-mono text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  />
                  {isTauriEnv() && (
                    <GlassButton
                      size="sm"
                      material="clear"
                      tint={0.35}
                      onClick={async () => {
                        const dir = await pickDirectory(
                          "Choose Models Directory",
                          modelsDir
                        );
                        if (dir) {
                          setModelsDir(dir);
                          await applyPatch("models directory", {
                            models_dir: dir,
                          });
                        }
                      }}
                      icon={<FolderOpen size={13} />}
                      iconPosition="start"
                    >
                      Choose…
                    </GlassButton>
                  )}
                  <GlassButton
                    size="sm"
                    material="tinted"
                    onClick={() =>
                      void applyPatch("models directory", {
                        models_dir: modelsDir.trim(),
                      })
                    }
                    className="bg-indigo-600 text-white"
                  >
                    Save
                  </GlassButton>
                </div>
              </div>

              <div className="px-5 py-4 flex flex-wrap items-center justify-between gap-4">
                <div className="min-w-0">
                  <div className="text-[13px] font-medium text-[var(--text-primary)] flex items-center gap-2">
                    <span>llama.cpp Runtime (llama-server)</span>
                    {engineStatus?.installed && (
                      <span className="px-2 py-0.5 rounded-full font-mono text-[10.5px] bg-[var(--success-soft)] text-[var(--success)]">
                        {engineStatus.version || "Installed"} ·{" "}
                        {(
                          engineStatus.backend ||
                          engineStatus.recommended_backend
                        ).toUpperCase()}
                      </span>
                    )}
                  </div>
                  <div className="text-[11.5px] font-mono text-[var(--text-muted)] truncate mt-0.5 selectable">
                    {engineInstalling && engineProgress
                      ? engineProgress.message
                      : engineStatus?.binary_path ||
                        `Not installed · Recommended: ${
                          engineStatus?.recommended_backend ?? "auto"
                        }`}
                  </div>
                </div>

                <GlassButton
                  size="sm"
                  material="clear"
                  tint={0.35}
                  disabled={engineInstalling}
                  onClick={() =>
                    onInstallOrUpdateEngine(Boolean(engineStatus?.installed))
                  }
                  icon={
                    engineInstalling ? (
                      <Loader2 size={13} className="animate-spin text-indigo-400" />
                    ) : (
                      <RefreshCw size={13} />
                    )
                  }
                  iconPosition="start"
                >
                  {engineInstalling
                    ? "Installing…"
                    : engineStatus?.installed
                    ? "Reinstall / Update"
                    : "Install Engine"}
                </GlassButton>
              </div>
            </div>
          </section>

          {/* API & Integrations */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
              <Globe size={14} className="text-indigo-400" />
              API & Integrations (OpenAI + Ollama Compatible)
            </div>

            <div className="p-5 space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <div className="text-[13px] font-medium text-[var(--text-primary)]">
                    Local Daemon Port
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)]">
                    Default <code className="font-mono">11435</code> coexists with Ollama, or switch to <code className="font-mono">11434</code>.
                  </div>
                </div>

                <div className="flex items-center gap-2">
                  <input
                    type="number"
                    min={1024}
                    max={65535}
                    value={portInput}
                    onChange={(e) => setPortInput(e.target.value)}
                    className="w-24 h-8 px-2.5 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] font-mono text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  />
                  <GlassButton
                    size="sm"
                    material="tinted"
                    onClick={() =>
                      void applyPatch("daemon port", { port: Number(portInput) })
                    }
                    className="bg-indigo-600 text-white"
                  >
                    Save
                  </GlassButton>
                </div>
              </div>

              {restartRequired && (
                <div className="px-3.5 py-2.5 rounded-xl bg-[var(--warning-soft)] text-[var(--warning)] text-[12px] flex items-center gap-2">
                  <AlertTriangle size={14} className="shrink-0" />
                  Port change saved. Restart Case for the new port to take effect.
                </div>
              )}

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                {[
                  {
                    key: "openai",
                    label: "OpenAI-Compatible Base URL",
                    url: openAiUrl,
                  },
                  {
                    key: "ollama",
                    label: "Ollama-Compatible Base URL",
                    url: ollamaUrl,
                  },
                ].map((item) => (
                  <div
                    key={item.key}
                    className="p-3 rounded-xl bg-[var(--bg-canvas)]/75 border border-[var(--border-hairline)] space-y-1.5"
                  >
                    <div className="text-[11px] text-[var(--text-muted)]">
                      {item.label}
                    </div>
                    <div className="flex items-center justify-between gap-2">
                      <code className="font-mono text-[12px] text-[var(--text-primary)] truncate selectable">
                        {item.url}
                      </code>
                      <button
                        type="button"
                        onClick={() => void copyText(item.key, item.url)}
                        className="p-1.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] shrink-0"
                        title="Copy URL"
                      >
                        {copiedKey === item.key ? (
                          <Check size={13} className="text-[var(--success)]" />
                        ) : (
                          <Copy size={13} />
                        )}
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </section>

          {/* Hugging Face Token */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center justify-between gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
              <div className="flex items-center gap-2">
                <KeyRound size={14} className="text-indigo-400" />
                Hugging Face Access Token
              </div>
              {hasHfToken && (
                <span className="px-2 py-0.5 rounded-full font-mono text-[10.5px] bg-[var(--success-soft)] text-[var(--success)]">
                  Configured
                </span>
              )}
            </div>
            <div className="p-5 space-y-3">
              <div className="text-[12px] text-[var(--text-muted)]">
                Optional. Stored locally in <code className="font-mono">config.json</code> to access gated Hugging Face repositories.
              </div>
              <div className="flex items-center gap-2">
                <div className="flex-1 relative">
                  <input
                    type={showToken ? "text" : "password"}
                    value={hfToken}
                    onChange={(e) => setHfToken(e.target.value)}
                    placeholder={
                      hasHfToken
                        ? "Token saved — paste a new hf_… token to replace"
                        : "hf_…"
                    }
                    className="w-full h-8 pl-3 pr-9 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] font-mono text-[12.5px] text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
                  />
                  <button
                    type="button"
                    onClick={() => setShowToken((v) => !v)}
                    className="absolute right-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  >
                    {showToken ? <EyeOff size={13} /> : <Eye size={13} />}
                  </button>
                </div>
                <GlassButton
                  size="sm"
                  material="tinted"
                  disabled={!hfToken.trim() || savingField === "Hugging Face token"}
                  onClick={async () => {
                    await applyPatch("Hugging Face token", {
                      hf_token: hfToken.trim(),
                    });
                    setHfToken("");
                    setShowToken(false);
                  }}
                  className="bg-indigo-600 text-white"
                >
                  Save Token
                </GlassButton>
                {hasHfToken && (
                  <GlassButton
                    size="sm"
                    material="clear"
                    tint={0.35}
                    disabled={savingField === "Hugging Face token"}
                    onClick={() => {
                      setHfToken("");
                      setShowToken(false);
                      void applyPatch("Hugging Face token", { hf_token: "" });
                    }}
                  >
                    Clear
                  </GlassButton>
                )}
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
};
