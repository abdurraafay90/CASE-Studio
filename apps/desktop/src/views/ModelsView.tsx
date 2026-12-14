import React, { useEffect, useMemo, useState } from "react";
import {
  Search,
  Download,
  FolderInput,
  Sparkles,
  MessageSquare,
  FileText,
  Trash2,
  Sliders,
  Pause,
  Play,
  X,
  ArrowUpRight,
  Loader2,
  Cpu,
  Heart,
  CheckCircle2,
  AlertCircle,
  PanelLeftOpen,
  WifiOff,
  Settings,
} from "lucide-react";
import {
  api,
  isOfflineModeError,
  type CuratedModel,
  type DownloadRecord,
  type HardwareProfile,
  type HfModelCard,
  type HfModelSummary,
  type HfQuantOption,
  type LoadedModelInfo,
  type ModelRecord,
  type PresetRecord,
} from "@/lib/api";
import {
  formatBytes,
  formatCompactNumber,
  formatContextLength,
  formatEta,
  formatSpeed,
} from "@/lib/format";
import { CapabilityPill, FitBadge } from "@/components/CapabilityPills";
import { ModelCardPanel } from "@/components/ModelCardPanel";
import { GlassButton, GlassTabs } from "@/components/liquid-glass";
import { GlassInput } from "@/components/liquid-glass/glass-input";
import { toast } from "@/components/liquid-glass/glass-toast";

export type ModelsTab = "installed" | "discover" | "downloads";

interface ModelsViewProps {
  tab: ModelsTab;
  onChangeTab: (tab: ModelsTab) => void;
  sidebarOpen: boolean;
  onToggleSidebar: () => void;
  models: ModelRecord[];
  presets: PresetRecord[];
  activeModel: LoadedModelInfo | null;
  downloads: DownloadRecord[];
  hardware: HardwareProfile | null;
  onChatWithModel: (modelId: string) => void;
  onOpenImportModal: () => void;
  onOpenCreatePreset: (baseModelId?: string) => void;
  onEditPreset: (preset: PresetRecord) => void;
  onDeleteModel: (id: string) => Promise<void>;
  onDeletePreset: (id: string) => Promise<void>;
  onStartDownload: (payload: {
    repo: string;
    quant?: string;
    filename?: string;
    mmproj_filename?: string;
    model_id?: string;
  }) => Promise<void>;
  onPauseDownload: (id: string) => void;
  onResumeDownload: (id: string) => void;
  onCancelDownload: (id: string) => void;
  offlineMode?: boolean;
  onOfflineBlocked?: (actionLabel: string) => void;
  onOpenOfflineSettings?: () => void;
}

const REPO_PATTERN = /^[a-zA-Z0-9._-]+\/[a-zA-Z0-9._-]+$/;

export const ModelsView: React.FC<ModelsViewProps> = ({
  tab,
  onChangeTab,
  sidebarOpen,
  onToggleSidebar,
  models,
  presets,
  activeModel,
  downloads,
  hardware,
  onChatWithModel,
  onOpenImportModal,
  onOpenCreatePreset,
  onEditPreset,
  onDeleteModel,
  onDeletePreset,
  onStartDownload,
  onPauseDownload,
  onResumeDownload,
  onCancelDownload,
  offlineMode = false,
  onOfflineBlocked,
  onOpenOfflineSettings,
}) => {
  const [curated, setCurated] = useState<CuratedModel[]>([]);
  const [curatedCategory, setCuratedCategory] = useState<string>("All");
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<HfModelSummary[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [hasSearched, setHasSearched] = useState(false);

  const [inspectingRepo, setInspectingRepo] = useState<string | null>(null);
  const [inspectingLocalModel, setInspectingLocalModel] =
    useState<ModelRecord | null>(null);
  const [modelCard, setModelCard] = useState<HfModelCard | null>(null);
  const [cardLoading, setCardLoading] = useState(false);
  const [cardError, setCardError] = useState<string | null>(null);

  useEffect(() => {
    api
      .getCuratedModels()
      .then(setCurated)
      .catch(() => {});
  }, []);

  const categories = useMemo(() => {
    const set = new Set<string>(["All"]);
    for (const c of curated) set.add(c.category);
    return Array.from(set);
  }, [curated]);

  const filteredCurated = useMemo(() => {
    if (curatedCategory === "All") return curated;
    return curated.filter((c) => c.category === curatedCategory);
  }, [curated, curatedCategory]);

  const activeDownloadsCount = useMemo(
    () =>
      downloads.filter((d) =>
        ["queued", "downloading", "paused", "verifying"].includes(d.status)
      ).length,
    [downloads]
  );

  const openRepoCard = async (repoId: string) => {
    if (offlineMode) {
      onOfflineBlocked?.(`open the Hugging Face model card for ${repoId}`);
      return;
    }
    setInspectingLocalModel(null);
    setInspectingRepo(repoId);
    setModelCard(null);
    setCardError(null);
    setCardLoading(true);
    try {
      const card = await api.getModelCard(repoId);
      setModelCard(card);
    } catch (err) {
      if (isOfflineModeError(err)) {
        closeCard();
        onOfflineBlocked?.(`open the Hugging Face model card for ${repoId}`);
      } else {
        setCardError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setCardLoading(false);
    }
  };

  const openInstalledCard = (m: ModelRecord) => {
    if (m.hf_repo && !m.model_card_md) {
      void openRepoCard(m.hf_repo);
      return;
    }
    setInspectingRepo(null);
    setModelCard(null);
    setCardError(null);
    setCardLoading(false);
    setInspectingLocalModel(m);
  };

  const closeCard = () => {
    setInspectingRepo(null);
    setInspectingLocalModel(null);
    setModelCard(null);
    setCardError(null);
  };

  const searchHubQuery = async (rawQuery: string) => {
    const q = rawQuery.trim();
    if (!q) {
      setHasSearched(false);
      setSearchResults([]);
      return;
    }
    if (offlineMode) {
      onOfflineBlocked?.("search Hugging Face Hub");
      return;
    }
    setSearching(true);
    setSearchError(null);
    setHasSearched(true);
    try {
      const results = await api.searchHub(q, "downloads", 24);
      setSearchResults(results);
    } catch (err) {
      if (isOfflineModeError(err)) {
        setHasSearched(false);
        onOfflineBlocked?.("search Hugging Face Hub");
      } else {
        setSearchError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setSearching(false);
    }
  };

  const runSearch = async (e?: React.FormEvent) => {
    e?.preventDefault();
    const q = searchQuery.trim();
    if (!q) {
      setHasSearched(false);
      setSearchResults([]);
      return;
    }
    if (REPO_PATTERN.test(q)) {
      void openRepoCard(q);
      return;
    }
    await searchHubQuery(q);
  };

  const handleSearchFromCard = (query: string) => {
    closeCard();
    onChangeTab("discover");
    setSearchQuery(query);
    void searchHubQuery(query);
  };

  const handlePullQuant = (card: HfModelCard, quant: HfQuantOption) => {
    if (offlineMode) {
      onOfflineBlocked?.(`download ${quant.model_id}`);
      return;
    }
    void onStartDownload({
      repo: card.repo_id,
      quant: quant.quant,
      filename: quant.primary_filename,
      mmproj_filename: quant.mmproj?.filename,
      model_id: quant.model_id,
    })
      .then(() => {
        toast.info(`Download started: ${quant.model_id}`);
      })
      .catch(() => {});
  };

  if (inspectingRepo || inspectingLocalModel) {
    return (
      <ModelCardPanel
        card={modelCard}
        localModel={inspectingLocalModel}
        loading={cardLoading}
        error={cardError}
        installedModels={models}
        downloads={downloads}
        onBack={closeCard}
        onSelectRepo={openRepoCard}
        onSearchHub={handleSearchFromCard}
        onPullQuant={handlePullQuant}
        onPauseDownload={onPauseDownload}
        onResumeDownload={onResumeDownload}
        onCancelDownload={onCancelDownload}
        onChatWithModel={onChatWithModel}
        offlineMode={offlineMode}
      />
    );
  }

  return (
    <div className="relative isolate flex-1 flex flex-col min-h-0 bg-[var(--bg-canvas)] overflow-hidden">
      {/* Subtle refractive backdrop aura */}
      <div aria-hidden className="pointer-events-none absolute inset-0 -z-10 overflow-hidden">
        <span
          className="absolute -top-24 left-1/3 h-64 w-96 rounded-full opacity-22 dark:opacity-18"
          style={{
            background:
              "radial-gradient(circle, rgba(91, 108, 249, 0.55) 0%, transparent 72%)",
          }}
        />
      </div>

      {/* Top Segmented Liquid Glass Header */}
      <div className="shrink-0 px-6 py-3 border-b border-[var(--border-hairline)] bg-[var(--bg-canvas)]/60 backdrop-blur-md">
        <div className="max-w-[1040px] mx-auto flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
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

            <GlassTabs
              aria-label="Models sections"
              size="sm"
              value={tab}
              onValueChange={(v) => onChangeTab(v as ModelsTab)}
              options={[
                {
                  value: "installed",
                  label: `Library (${models.length + presets.length})`,
                },
                { value: "discover", label: "Discover" },
                {
                  value: "downloads",
                  label:
                    activeDownloadsCount > 0
                      ? `Downloads (${activeDownloadsCount})`
                      : "Downloads",
                },
              ]}
            />
          </div>

          <div className="flex items-center gap-2">
            {models.length > 0 && (
              <GlassButton
                size="sm"
                material="clear"
                tint={0.35}
                onClick={() => onOpenCreatePreset()}
                icon={<Sparkles size={13} className="text-indigo-400" />}
                iconPosition="start"
              >
                New Preset
              </GlassButton>
            )}
            <GlassButton
              size="sm"
              material="tinted"
              onClick={onOpenImportModal}
              icon={<FolderInput size={13} />}
              iconPosition="start"
              className="bg-indigo-600 text-white"
            >
              Import .gguf
            </GlassButton>
          </div>
        </div>
      </div>

      {/* Main Content */}
      <div className="flex-1 overflow-y-auto px-6 py-5">
        <div className="max-w-[1040px] mx-auto space-y-6 pb-8">
          {/* INSTALLED TAB */}
          {tab === "installed" && (
            <>
              {models.length === 0 && presets.length === 0 ? (
                <div className="py-16 text-center rounded-2xl studio-card space-y-2">
                  <div className="text-[15px] font-semibold text-[var(--text-primary)]">
                    No local models installed yet
                  </div>
                  <p className="text-[12.5px] text-[var(--text-muted)]">
                    Pull a curated model from Hugging Face or import an existing{" "}
                    <code className="font-mono text-[var(--text-secondary)]">.gguf</code> file.
                  </p>
                  <div className="pt-3 flex items-center justify-center gap-3">
                    <GlassButton
                      size="md"
                      material="tinted"
                      onClick={() => onChangeTab("discover")}
                      className="bg-indigo-600 text-white"
                    >
                      Browse Discover
                    </GlassButton>
                    <GlassButton
                      size="md"
                      material="clear"
                      tint={0.35}
                      onClick={onOpenImportModal}
                    >
                      Import .gguf
                    </GlassButton>
                  </div>
                </div>
              ) : (
                <>
                  {/* Custom Presets Section */}
                  {presets.length > 0 && (
                    <section className="space-y-2.5">
                      <div className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                        Custom Presets ({presets.length})
                      </div>
                      <div className="rounded-2xl studio-card divide-y divide-[var(--border-hairline)] overflow-hidden">
                        {presets.map((p) => (
                          <div
                            key={p.id}
                            className="px-4 py-3 flex flex-wrap items-center justify-between gap-3 hover:bg-[var(--bg-hover)] transition-colors"
                          >
                            <div className="min-w-0">
                              <div className="flex items-center gap-2 flex-wrap">
                                <span className="font-mono text-[13px] font-semibold text-[var(--text-primary)]">
                                  {p.id}
                                </span>
                                <CapabilityPill cap="custom" />
                                {activeModel?.model_id === p.id && (
                                  <span className="px-1.5 py-0.5 rounded-full text-[10px] font-mono bg-[var(--success-soft)] text-[var(--success)]">
                                    Loaded
                                  </span>
                                )}
                              </div>
                              <div className="mt-0.5 text-[11.5px] text-[var(--text-muted)] font-mono truncate">
                                FROM {p.base_model_id}
                                {p.parameters.temperature != null
                                  ? ` · temp ${p.parameters.temperature}`
                                  : ""}
                                {p.parameters.num_ctx
                                  ? ` · ctx ${formatContextLength(p.parameters.num_ctx)}`
                                  : ""}
                              </div>
                            </div>

                            <div className="flex items-center gap-2 shrink-0">
                              <GlassButton
                                size="sm"
                                material="tinted"
                                onClick={() => onChatWithModel(p.id)}
                                icon={<MessageSquare size={12} />}
                                iconPosition="start"
                                className="bg-indigo-600 text-white"
                              >
                                Chat
                              </GlassButton>
                              <GlassButton
                                size="sm"
                                material="clear"
                                tint={0.35}
                                onClick={() => onEditPreset(p)}
                                icon={<Sliders size={12} />}
                                iconPosition="start"
                              >
                                Edit
                              </GlassButton>
                              <button
                                type="button"
                                onClick={() => void onDeletePreset(p.id)}
                                title="Delete preset"
                                className="h-8 w-8 rounded-full text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--danger-soft)] flex items-center justify-center transition-colors"
                              >
                                <Trash2 size={13} />
                              </button>
                            </div>
                          </div>
                        ))}
                      </div>
                    </section>
                  )}

                  {/* Installed Base Models */}
                  <section className="space-y-2.5">
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                      Local GGUF Models ({models.length})
                    </div>
                    <div className="rounded-2xl studio-card divide-y divide-[var(--border-hairline)] overflow-hidden">
                      {models.map((m) => {
                        const isLoaded = activeModel?.base_model_id === m.id;
                        return (
                          <div
                            key={m.id}
                            className="px-4 py-3.5 flex flex-wrap items-center justify-between gap-3 hover:bg-[var(--bg-hover)] transition-colors"
                          >
                            <div className="min-w-0 space-y-1">
                              <div className="flex items-center gap-2 flex-wrap">
                                <span className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                                  {m.display_name || m.id}
                                </span>
                                {m.quantization && (
                                  <span className="px-1.5 py-0.5 rounded-md font-mono text-[10.5px] bg-[var(--bg-canvas)] border border-[var(--border-hairline)] text-[var(--text-secondary)]">
                                    {m.quantization}
                                  </span>
                                )}
                                {m.capabilities.map((cap) => (
                                  <CapabilityPill key={cap} cap={cap} />
                                ))}
                                {isLoaded && (
                                  <span className="px-1.5 py-0.5 rounded-full text-[10px] font-mono bg-[var(--success-soft)] text-[var(--success)]">
                                    Loaded
                                  </span>
                                )}
                              </div>
                              <div className="flex items-center gap-3 text-[11.5px] font-mono text-[var(--text-muted)]">
                                <span className="truncate max-w-[260px]">{m.id}</span>
                                <span>{formatBytes(m.file_size_bytes)}</span>
                                {m.context_length && (
                                  <span>{formatContextLength(m.context_length)} ctx</span>
                                )}
                                {m.architecture && <span>{m.architecture}</span>}
                              </div>
                            </div>

                            <div className="flex items-center gap-2 shrink-0">
                              <GlassButton
                                size="sm"
                                material="tinted"
                                onClick={() => onChatWithModel(m.id)}
                                icon={<MessageSquare size={12} />}
                                iconPosition="start"
                                className="bg-indigo-600 text-white"
                              >
                                Chat
                              </GlassButton>
                              <GlassButton
                                size="sm"
                                material="clear"
                                tint={0.35}
                                onClick={() => openInstalledCard(m)}
                                icon={<FileText size={12} />}
                                iconPosition="start"
                              >
                                Card
                              </GlassButton>
                              <GlassButton
                                size="sm"
                                material="clear"
                                tint={0.35}
                                onClick={() => onOpenCreatePreset(m.id)}
                                icon={<Sparkles size={12} />}
                                iconPosition="start"
                              >
                                Preset
                              </GlassButton>
                              <button
                                type="button"
                                onClick={() => void onDeleteModel(m.id)}
                                title="Delete model"
                                className="h-8 w-8 rounded-full text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--danger-soft)] flex items-center justify-center transition-colors"
                              >
                                <Trash2 size={13} />
                              </button>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </section>
                </>
              )}
            </>
          )}

          {/* DISCOVER TAB */}
          {tab === "discover" && (
            <>
              <div className="space-y-3">
                <form
                  onSubmit={(e) => void runSearch(e)}
                  className="flex items-center gap-2.5"
                >
                  <GlassInput
                    size="md"
                    value={searchQuery}
                    onValueChange={(v) => setSearchQuery(v)}
                    placeholder="Search Hugging Face GGUF models, or paste owner/repo directly…"
                    start={<Search size={14} className="opacity-65" />}
                    className="flex-1 w-full"
                  />
                  <GlassButton
                    type="submit"
                    size="md"
                    material="tinted"
                    disabled={searching}
                    className="bg-indigo-600 text-white shrink-0"
                  >
                    {searching ? (
                      <Loader2 size={14} className="animate-spin" />
                    ) : REPO_PATTERN.test(searchQuery.trim()) ? (
                      <span className="inline-flex items-center gap-1">
                        Open Card
                        <ArrowUpRight size={14} />
                      </span>
                    ) : (
                      "Search HF"
                    )}
                  </GlassButton>
                </form>

                {offlineMode && (
                  <div className="px-4 py-3 rounded-xl bg-emerald-500/10 border border-emerald-500/25 flex flex-wrap items-center justify-between gap-3 text-[12px]">
                    <span className="flex items-center gap-2 text-emerald-300">
                      <WifiOff size={14} className="shrink-0" />
                      <span>
                        Offline Mode is active — internet access is turned off. Turn it back on in Settings to search or download models.
                      </span>
                    </span>
                    {onOpenOfflineSettings && (
                      <GlassButton
                        size="sm"
                        material="clear"
                        tint={0.35}
                        onClick={onOpenOfflineSettings}
                        icon={<Settings size={12} />}
                        iconPosition="start"
                      >
                        Offline Settings
                      </GlassButton>
                    )}
                  </div>
                )}

                {hardware && (
                  <div className="px-4 py-2.5 rounded-xl studio-card flex items-center justify-between gap-2 text-[12px]">
                    <span className="flex items-center gap-2 text-[var(--text-muted)] min-w-0">
                      <Cpu size={13} className="text-indigo-400 shrink-0" />
                      <span className="truncate font-mono text-[var(--text-secondary)]">
                        {hardware.summary}
                      </span>
                    </span>
                    <span className="font-mono text-[11px] uppercase text-[var(--text-faint)] shrink-0">
                      Backend: {hardware.recommended_backend}
                    </span>
                  </div>
                )}
              </div>

              {/* Live Hugging Face Search Results */}
              {hasSearched && (
                <section className="space-y-2.5">
                  <div className="flex items-center justify-between">
                    <span className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                      {searching
                        ? "Hugging Face GGUF Results — Searching…"
                        : `Hugging Face GGUF Results (${searchResults.length})`}
                    </span>
                    <button
                      type="button"
                      onClick={() => {
                        setHasSearched(false);
                        setSearchQuery("");
                        setSearchResults([]);
                      }}
                      className="text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                    >
                      Clear search
                    </button>
                  </div>

                  {searchError && (
                    <div className="p-3 rounded-xl bg-[var(--danger-soft)] text-[var(--danger)] text-[12.5px]">
                      {searchError}
                    </div>
                  )}

                  {!searching && searchResults.length === 0 && !searchError ? (
                    <div className="p-6 rounded-2xl studio-card text-center text-[12.5px] text-[var(--text-muted)]">
                      No GGUF repositories found for "{searchQuery}".
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                      {searchResults.map((item) => (
                        <button
                          key={item.repo_id}
                          type="button"
                          onClick={() => void openRepoCard(item.repo_id)}
                          className="p-4 rounded-2xl studio-card hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)] text-left transition-all space-y-2"
                        >
                          <div className="flex items-start justify-between gap-2">
                            <div className="min-w-0">
                              <div className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                                {item.name}
                              </div>
                              <div className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                                {item.repo_id}
                              </div>
                            </div>
                            <ArrowUpRight
                              size={14}
                              className="text-[var(--text-faint)] shrink-0"
                            />
                          </div>
                          <div className="flex items-center justify-between gap-2 pt-1">
                            <div className="flex flex-wrap gap-1">
                              {item.capabilities.slice(0, 3).map((cap) => (
                                <CapabilityPill key={cap} cap={cap} />
                              ))}
                            </div>
                            <div className="flex items-center gap-2.5 font-mono text-[11px] text-[var(--text-faint)] shrink-0">
                              <span className="inline-flex items-center gap-1">
                                <Download size={10} />
                                {formatCompactNumber(item.downloads)}
                              </span>
                              <span className="inline-flex items-center gap-1">
                                <Heart size={10} />
                                {formatCompactNumber(item.likes)}
                              </span>
                            </div>
                          </div>
                        </button>
                      ))}
                    </div>
                  )}
                </section>
              )}

              {/* Curated Starter Shelf */}
              <section className="space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                    Curated Starter Shelf
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {categories.map((cat) => (
                      <button
                        key={cat}
                        type="button"
                        onClick={() => setCuratedCategory(cat)}
                        className={`h-6.5 px-2.5 rounded-full text-[11.5px] transition-colors ${
                          curatedCategory === cat
                            ? "bg-[var(--accent-soft)] text-indigo-400 font-medium border border-indigo-400/30"
                            : "text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] border border-transparent"
                        }`}
                      >
                        {cat}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
                  {filteredCurated.map((item) => (
                    <div
                      key={item.id}
                      className="p-4 rounded-2xl studio-card hover:border-[var(--border-strong)] transition-all flex flex-col justify-between gap-3.5"
                    >
                      <div className="space-y-1.5">
                        <div className="flex items-start justify-between gap-2">
                          <div>
                            <div className="flex items-center gap-2">
                              <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
                                {item.name}
                              </h3>
                              <span className="font-mono text-[11px] text-[var(--text-muted)]">
                                {item.parameter_label}
                              </span>
                            </div>
                            <div className="font-mono text-[11px] text-[var(--text-faint)]">
                              {item.hf_repo}
                            </div>
                          </div>
                          <FitBadge fit={item.fit} compact />
                        </div>

                        <p className="text-[12.5px] text-[var(--text-muted)]">
                          {item.tagline}
                        </p>

                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          {item.capabilities.map((cap) => (
                            <CapabilityPill key={cap} cap={cap} />
                          ))}
                          <span className="font-mono text-[10.5px] text-[var(--text-faint)] ml-auto">
                            {item.default_quant} · ~{formatBytes(item.approx_size_bytes)} ·{" "}
                            {formatContextLength(item.context_length)} ctx
                          </span>
                        </div>
                      </div>

                      <div className="pt-3 border-t border-[var(--border-hairline)] flex items-center justify-between gap-2">
                        <GlassButton
                          size="sm"
                          material="clear"
                          tint={0.35}
                          onClick={() => void openRepoCard(item.hf_repo)}
                          icon={<FileText size={12} />}
                          iconPosition="start"
                        >
                          Card & Quants
                        </GlassButton>
                        <GlassButton
                          size="sm"
                          material="tinted"
                          onClick={() => {
                            if (offlineMode) {
                              onOfflineBlocked?.(`download ${item.name} (${item.default_quant})`);
                              return;
                            }
                            void onStartDownload({
                              repo: item.hf_repo,
                              quant: item.default_quant,
                              model_id: item.id,
                            })
                              .then(() => {
                                toast.info(`Pulling ${item.name} (${item.default_quant})`);
                                onChangeTab("downloads");
                              })
                              .catch(() => {});
                          }}
                          icon={<Download size={12} />}
                          iconPosition="start"
                          className="bg-indigo-600 text-white"
                        >
                          Pull {item.default_quant}
                        </GlassButton>
                      </div>
                    </div>
                  ))}
                </div>
              </section>
            </>
          )}

          {/* DOWNLOADS TAB */}
          {tab === "downloads" && (
            <section className="space-y-3">
              {downloads.length === 0 ? (
                <div className="py-16 text-center rounded-2xl studio-card">
                  <div className="text-[14px] font-medium text-[var(--text-primary)]">
                    No downloads in queue
                  </div>
                  <p className="mt-1 text-[12.5px] text-[var(--text-muted)]">
                    Resumable Hugging Face GGUF downloads with SHA-256 verification appear here.
                  </p>
                </div>
              ) : (
                <div className="rounded-2xl studio-card divide-y divide-[var(--border-hairline)] overflow-hidden">
                  {downloads.map((dl) => {
                    const pct =
                      dl.bytes_total > 0
                        ? Math.min(
                            100,
                            Math.round((dl.bytes_downloaded / dl.bytes_total) * 100)
                          )
                        : 0;
                    const isActive =
                      dl.status === "downloading" ||
                      dl.status === "queued" ||
                      dl.status === "verifying";

                    return (
                      <div key={dl.id} className="p-4 space-y-2.5">
                        <div className="flex flex-wrap items-start justify-between gap-3">
                          <div className="min-w-0">
                            <div className="flex items-center gap-2">
                              <span className="font-mono text-[13px] font-semibold text-[var(--text-primary)]">
                                {dl.model_id}
                              </span>
                              <span
                                className={`px-2 py-0.5 rounded-full text-[10.5px] font-mono capitalize ${
                                  dl.status === "completed"
                                    ? "bg-[var(--success-soft)] text-[var(--success)]"
                                    : dl.status === "failed"
                                    ? "bg-[var(--danger-soft)] text-[var(--danger)]"
                                    : dl.status === "paused"
                                    ? "bg-[var(--warning-soft)] text-[var(--warning)]"
                                    : "bg-[var(--accent-soft)] text-indigo-400"
                                }`}
                              >
                                {dl.status}
                              </span>
                            </div>
                            <div className="mt-0.5 font-mono text-[11.5px] text-[var(--text-muted)] truncate">
                              {dl.hf_repo}
                              {dl.current_file ? ` · ${dl.current_file}` : ""}
                            </div>
                          </div>

                          <div className="flex items-center gap-2 shrink-0">
                            {dl.status === "downloading" && (
                              <GlassButton
                                size="sm"
                                material="clear"
                                tint={0.35}
                                onClick={() => onPauseDownload(dl.id)}
                                icon={<Pause size={12} />}
                                iconPosition="start"
                              >
                                Pause
                              </GlassButton>
                            )}
                            {(dl.status === "paused" || dl.status === "failed") && (
                              <GlassButton
                                size="sm"
                                material="tinted"
                                onClick={() => onResumeDownload(dl.id)}
                                icon={<Play size={12} />}
                                iconPosition="start"
                                className="bg-indigo-600 text-white"
                              >
                                Resume
                              </GlassButton>
                            )}
                            {(isActive || dl.status === "paused") && (
                              <GlassButton
                                size="sm"
                                material="clear"
                                tint={0.35}
                                onClick={() => onCancelDownload(dl.id)}
                                icon={<X size={12} />}
                                iconPosition="start"
                              >
                                Cancel
                              </GlassButton>
                            )}
                            {dl.status === "completed" && (
                              <GlassButton
                                size="sm"
                                material="tinted"
                                onClick={() => onChatWithModel(dl.model_id)}
                                icon={<CheckCircle2 size={12} />}
                                iconPosition="start"
                                className="bg-emerald-600 text-white"
                              >
                                Open in Chat
                              </GlassButton>
                            )}
                          </div>
                        </div>

                        {dl.status !== "completed" && dl.status !== "cancelled" && (
                          <div className="space-y-1.5">
                            <div className="h-1.5 w-full rounded-full bg-[var(--bg-canvas)] overflow-hidden border border-[var(--border-hairline)]">
                              <div
                                className={`h-full transition-all duration-200 ${
                                  dl.status === "failed"
                                    ? "bg-[var(--danger)]"
                                    : dl.status === "paused"
                                    ? "bg-[var(--warning)]"
                                    : "bg-indigo-500"
                                }`}
                                style={{ width: `${pct}%` }}
                              />
                            </div>
                            <div className="flex items-center justify-between text-[11px] font-mono text-[var(--text-muted)]">
                              <span>
                                {formatBytes(dl.bytes_downloaded)}
                                {dl.bytes_total > 0
                                  ? ` / ${formatBytes(dl.bytes_total)} (${pct}%)`
                                  : ""}
                              </span>
                              <span>
                                {dl.status === "verifying"
                                  ? "Verifying SHA-256…"
                                  : dl.speed_bytes_per_sec > 0
                                  ? `${formatSpeed(dl.speed_bytes_per_sec)}${
                                      dl.eta_seconds
                                        ? ` · ETA ${formatEta(dl.eta_seconds)}`
                                        : ""
                                    }`
                                  : ""}
                              </span>
                            </div>
                          </div>
                        )}

                        {dl.error_message && (
                          <div className="flex items-center gap-1.5 text-[12px] text-[var(--danger)]">
                            <AlertCircle size={13} className="shrink-0" />
                            <span>{dl.error_message}</span>
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          )}
        </div>
      </div>
    </div>
  );
};
