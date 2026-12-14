import React, { useEffect, useMemo, useState } from "react";
import {
  Search,
  Box,
  Sparkles,
  Plus,
  Settings,
  Power,
  Sun,
  Moon,
  Compass,
  FolderInput,
  Terminal,
} from "lucide-react";
import type {
  LoadedModelInfo,
  ModelRecord,
  PresetRecord,
  ThemeMode,
} from "@/lib/api";
import { formatBytes } from "@/lib/format";

interface CommandItem {
  id: string;
  section: "Models" | "Presets" | "Actions";
  title: string;
  subtitle?: string;
  badge?: string;
  icon: React.ReactNode;
  onSelect: () => void;
}

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  models: ModelRecord[];
  presets: PresetRecord[];
  activeModel: LoadedModelInfo | null;
  selectedModelId: string;
  theme: ThemeMode;
  onSelectModel: (modelId: string) => void;
  onNewChat: () => void;
  onOpenServer: () => void;
  onOpenModels: (tab?: "installed" | "discover" | "downloads") => void;
  onOpenImport: () => void;
  onOpenSettings: () => void;
  onUnloadModel: () => void;
  onToggleTheme: () => void;
}

export const CommandPalette: React.FC<CommandPaletteProps> = ({
  open,
  onClose,
  models,
  presets,
  activeModel,
  selectedModelId,
  theme,
  onSelectModel,
  onNewChat,
  onOpenServer,
  onOpenModels,
  onOpenImport,
  onOpenSettings,
  onUnloadModel,
  onToggleTheme,
}) => {
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);

  useEffect(() => {
    if (open) {
      setQuery("");
      setCursor(0);
    }
  }, [open]);

  const items = useMemo<CommandItem[]>(() => {
    const list: CommandItem[] = [];

    for (const preset of presets) {
      list.push({
        id: `preset:${preset.id}`,
        section: "Presets",
        title: preset.id,
        subtitle: `Custom preset · base ${preset.base_model_id}`,
        badge: selectedModelId === preset.id ? "Selected" : "Custom",
        icon: <Sparkles size={14} className="text-indigo-400" />,
        onSelect: () => {
          onSelectModel(preset.id);
          onClose();
        },
      });
    }

    for (const m of models) {
      const parts = [
        m.quantization,
        m.parameter_label,
        formatBytes(m.file_size_bytes),
      ].filter(Boolean);
      list.push({
        id: `model:${m.id}`,
        section: "Models",
        title: m.display_name || m.id,
        subtitle: `${m.id} · ${parts.join(" · ")}`,
        badge:
          activeModel?.model_id === m.id
            ? "Loaded"
            : selectedModelId === m.id
            ? "Selected"
            : undefined,
        icon: <Box size={14} className="text-[var(--text-muted)]" />,
        onSelect: () => {
          onSelectModel(m.id);
          onClose();
        },
      });
    }

    list.push(
      {
        id: "action:new-chat",
        section: "Actions",
        title: "New Chat",
        subtitle: "Start a fresh conversation",
        badge: "Ctrl N",
        icon: <Plus size={14} className="text-indigo-400" />,
        onSelect: () => {
          onNewChat();
          onClose();
        },
      },
      {
        id: "action:server",
        section: "Actions",
        title: "Open Local Model Server",
        subtitle: "Inspect OpenAI & Ollama endpoints and loaded runtime",
        icon: <Terminal size={14} className="text-[var(--text-muted)]" />,
        onSelect: () => {
          onOpenServer();
          onClose();
        },
      },
      {
        id: "action:discover",
        section: "Actions",
        title: "Discover & Download Models",
        subtitle: "Browse curated models and Hugging Face GGUF hub",
        icon: <Compass size={14} className="text-[var(--text-muted)]" />,
        onSelect: () => {
          onOpenModels("discover");
          onClose();
        },
      },
      {
        id: "action:import",
        section: "Actions",
        title: "Import Local .gguf File",
        subtitle: "Register a local GGUF model from disk",
        icon: <FolderInput size={14} className="text-[var(--text-muted)]" />,
        onSelect: () => {
          onOpenImport();
          onClose();
        },
      },
      {
        id: "action:theme",
        section: "Actions",
        title:
          theme === "dark"
            ? "Switch to Light Mode"
            : "Switch to Obsidian Dark Mode",
        subtitle: "Toggle interface appearance",
        icon:
          theme === "dark" ? (
            <Sun size={14} className="text-[var(--text-muted)]" />
          ) : (
            <Moon size={14} className="text-[var(--text-muted)]" />
          ),
        onSelect: () => {
          onToggleTheme();
          onClose();
        },
      },
      {
        id: "action:settings",
        section: "Actions",
        title: "Open Settings",
        subtitle: "Hardware, storage, API ports, Hugging Face token",
        badge: "Ctrl ,",
        icon: <Settings size={14} className="text-[var(--text-muted)]" />,
        onSelect: () => {
          onOpenSettings();
          onClose();
        },
      }
    );

    if (activeModel) {
      list.push({
        id: "action:unload",
        section: "Actions",
        title: `Unload ${activeModel.model_id}`,
        subtitle: `Free ${formatBytes(activeModel.estimated_ram_bytes)} of memory`,
        icon: <Power size={14} className="text-[var(--danger)]" />,
        onSelect: () => {
          onUnloadModel();
          onClose();
        },
      });
    }

    const q = query.trim().toLowerCase();
    if (!q) return list;
    return list.filter(
      (item) =>
        item.title.toLowerCase().includes(q) ||
        (item.subtitle?.toLowerCase().includes(q) ?? false) ||
        item.section.toLowerCase().includes(q)
    );
  }, [
    models,
    presets,
    activeModel,
    selectedModelId,
    theme,
    query,
    onSelectModel,
    onNewChat,
    onOpenServer,
    onOpenModels,
    onOpenImport,
    onOpenSettings,
    onUnloadModel,
    onToggleTheme,
    onClose,
  ]);

  useEffect(() => {
    setCursor(0);
  }, [query]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        setCursor((c) => (items.length ? (c + 1) % items.length : 0));
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setCursor((c) =>
          items.length ? (c - 1 + items.length) % items.length : 0
        );
      } else if (e.key === "Enter") {
        e.preventDefault();
        items[cursor]?.onSelect();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, items, cursor, onClose]);

  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center pt-[14vh] bg-black/50 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className="w-full max-w-[560px] mx-4 rounded-2xl studio-card border border-[var(--border-strong)] overflow-hidden"
        style={{ boxShadow: "var(--shadow-floating)" }}
      >
        <div className="flex items-center gap-2.5 px-4 h-12 border-b border-[var(--border-hairline)]">
          <Search size={15} className="text-[var(--text-muted)] shrink-0" />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Pick a model, preset, or run command…"
            className="flex-1 bg-transparent text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none"
          />
          <kbd className="font-mono text-[10px] text-[var(--text-faint)] px-1.5 py-0.5 rounded-md bg-[var(--bg-canvas)] border border-[var(--border-hairline)]">
            ESC
          </kbd>
        </div>

        <div className="max-h-[360px] overflow-y-auto p-2">
          {items.length === 0 ? (
            <div className="py-8 text-center text-[12.5px] text-[var(--text-muted)]">
              No matching models or commands.
            </div>
          ) : (
            items.map((item, idx) => {
              const showSectionHeader =
                idx === 0 || items[idx - 1].section !== item.section;
              const isSelected = idx === cursor;

              return (
                <React.Fragment key={item.id}>
                  {showSectionHeader && (
                    <div className="px-2.5 pt-2 pb-1 text-[10.5px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                      {item.section}
                    </div>
                  )}
                  <button
                    type="button"
                    onMouseEnter={() => setCursor(idx)}
                    onClick={item.onSelect}
                    className={`w-full px-3 py-2 rounded-xl flex items-center justify-between gap-3 text-left transition-colors ${
                      isSelected
                        ? "bg-[var(--bg-active)] text-[var(--text-primary)]"
                        : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                    }`}
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      <span className="shrink-0">{item.icon}</span>
                      <div className="min-w-0">
                        <div className="text-[13px] font-medium truncate text-[var(--text-primary)]">
                          {item.title}
                        </div>
                        {item.subtitle && (
                          <div className="text-[11.5px] text-[var(--text-muted)] truncate font-mono">
                            {item.subtitle}
                          </div>
                        )}
                      </div>
                    </div>
                    {item.badge && (
                      <span className="shrink-0 px-2 py-0.5 rounded-full text-[10.5px] font-mono bg-[var(--bg-canvas)] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                        {item.badge}
                      </span>
                    )}
                  </button>
                </React.Fragment>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
