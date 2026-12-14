import React, { useMemo, useState } from "react";
import {
  MessageSquare,
  Terminal,
  Library,
  Search,
  Settings,
  Pencil,
  Trash2,
  Check,
  X,
  ArrowDownToLine,
  PanelLeftClose,
  SquarePen,
  Sun,
  Moon,
  Compass,
  FolderPlus,
} from "lucide-react";
import type { ChatRecord, DownloadRecord, ThemeMode } from "@/lib/api";
import { groupByDate } from "@/lib/format";
import {
  GlassButton,
  GlassButtonGroup,
  GlassButtonGroupItem,
  GlassButtonGroupSeparator,
} from "@/components/liquid-glass";
import { GlassInput } from "@/components/liquid-glass/glass-input";
import type { ModelsTab } from "@/views/ModelsView";

export type AppView = "chat" | "server" | "models" | "settings";

interface SidebarProps {
  open: boolean;
  onToggleSidebar: () => void;
  activeView: AppView;
  modelsTab: ModelsTab;
  onSelectView: (view: AppView, modelsTab?: ModelsTab) => void;
  chats: ChatRecord[];
  activeChatId: string | null;
  streamingChatIds?: Set<string>;
  onNewChat: () => void;
  onSelectChat: (chatId: string) => void;
  onRenameChat: (chatId: string, title: string) => Promise<void>;
  onDeleteChat: (chatId: string) => Promise<void>;
  downloads: DownloadRecord[];
  modelCount: number;
  daemonOnline: boolean;
  engineInstalled: boolean;
  onInstallEngine: () => void;
  theme: ThemeMode;
  onToggleTheme: () => void;
}

export const Sidebar: React.FC<SidebarProps> = ({
  open,
  onToggleSidebar,
  activeView,
  modelsTab,
  onSelectView,
  chats,
  activeChatId,
  streamingChatIds,
  onNewChat,
  onSelectChat,
  onRenameChat,
  onDeleteChat,
  downloads,
  modelCount,
  daemonOnline,
  engineInstalled,
  onInstallEngine,
  theme,
  onToggleTheme,
}) => {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState("");
  const [chatSearch, setChatSearch] = useState("");

  const filteredChats = useMemo(() => {
    const q = chatSearch.trim().toLowerCase();
    if (!q) return chats;
    return chats.filter((c) => (c.title || "Unnamed Chat").toLowerCase().includes(q));
  }, [chats, chatSearch]);

  const groupedChats = useMemo(() => groupByDate(filteredChats), [filteredChats]);

  const activeDownloads = useMemo(
    () =>
      downloads.filter(
        (d) =>
          d.status === "downloading" ||
          d.status === "queued" ||
          d.status === "verifying"
      ),
    [downloads]
  );

  const avgDownloadPct = useMemo(() => {
    if (activeDownloads.length === 0) return null;
    const totalBytes = activeDownloads.reduce((acc, d) => acc + d.bytes_total, 0);
    const doneBytes = activeDownloads.reduce((acc, d) => acc + d.bytes_downloaded, 0);
    if (totalBytes <= 0) return 0;
    return Math.min(100, Math.round((doneBytes / totalBytes) * 100));
  }, [activeDownloads]);

  if (!open) return null;

  const commitRename = async (chatId: string) => {
    const trimmed = editTitle.trim();
    setEditingId(null);
    if (!trimmed) return;
    await onRenameChat(chatId, trimmed);
  };

  const navItems: {
    id: string;
    label: string;
    icon: React.ReactNode;
    active: boolean;
    badge?: React.ReactNode;
    onClick: () => void;
  }[] = [
    {
      id: "chat",
      label: "Chat",
      icon: <MessageSquare size={15} />,
      active: activeView === "chat",
      onClick: () => onSelectView("chat"),
    },
    {
      id: "server",
      label: "Model Server",
      icon: <Terminal size={15} />,
      active: activeView === "server",
      badge: (
        <span
          className={`h-1.5 w-1.5 rounded-full ${
            daemonOnline ? "bg-emerald-400" : "bg-amber-400"
          }`}
        />
      ),
      onClick: () => onSelectView("server"),
    },
    {
      id: "library",
      label: "Library",
      icon: <Library size={15} />,
      active: activeView === "models" && modelsTab === "installed",
      badge: (
        <span className="font-mono text-[10.5px] opacity-65">{modelCount}</span>
      ),
      onClick: () => onSelectView("models", "installed"),
    },
    {
      id: "discover",
      label: "Model Search",
      icon: <Compass size={15} />,
      active: activeView === "models" && modelsTab === "discover",
      onClick: () => onSelectView("models", "discover"),
    },
    {
      id: "downloads",
      label: "Downloads",
      icon: <ArrowDownToLine size={15} />,
      active: activeView === "models" && modelsTab === "downloads",
      badge:
        activeDownloads.length > 0 ? (
          <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full text-[10px] font-mono bg-indigo-500/25 text-indigo-300">
            {avgDownloadPct !== null ? `${avgDownloadPct}%` : activeDownloads.length}
          </span>
        ) : undefined,
      onClick: () => onSelectView("models", "downloads"),
    },
  ];

  return (
    <aside className="relative w-[256px] shrink-0 h-full studio-pane border-r border-[var(--border-hairline)] flex flex-col select-none z-20 overflow-hidden">
      {/* Subtle ambient glow inside sidebar top so Liquid Glass controls refract depth */}
      <div
        aria-hidden
        className="pointer-events-none absolute -top-16 -left-16 h-48 w-64 rounded-full opacity-35 dark:opacity-25"
        style={{
          background:
            "radial-gradient(circle, rgba(99, 102, 241, 0.45) 0%, rgba(56, 189, 248, 0.14) 55%, transparent 75%)",
        }}
      />

      {/* Top Strip: Sidebar toggle + Engine/Status pill (matches LM Studio top-left) */}
      <div className="relative z-10 px-3 pt-2.5 pb-2 flex items-center gap-2">
        <GlassButton
          size="sm"
          material="clear"
          tint={0.35}
          aria-label="Collapse sidebar"
          title="Collapse sidebar (Ctrl+B)"
          onClick={onToggleSidebar}
          className="w-8 !px-0"
        >
          <PanelLeftClose size={14} />
        </GlassButton>

        {!engineInstalled ? (
          <GlassButton
            size="sm"
            material="tinted"
            onClick={onInstallEngine}
            className="bg-indigo-500 text-white text-[12px]"
          >
            Setup Engine
          </GlassButton>
        ) : (
          <GlassButton
            size="sm"
            material="tinted"
            onClick={onNewChat}
            className="flex-1 bg-indigo-500/90 text-white text-[12px]"
            icon={<SquarePen size={13} />}
            iconPosition="start"
          >
            New Chat
          </GlassButton>
        )}
      </div>

      {/* Primary LM Studio Navigation Rail */}
      <nav className="relative z-10 px-2.5 pb-2.5 space-y-1">
        {navItems.map((item) => (
          <button
            key={item.id}
            type="button"
            onClick={item.onClick}
            className={`w-full h-8.5 px-2.5 rounded-xl text-[13px] font-medium flex items-center justify-between transition-all ${
              item.active
                ? "bg-[var(--accent)]/24 text-[var(--text-primary)] border border-[var(--accent)]/40 shadow-[inset_0_1px_0_rgba(255,255,255,0.18)]"
                : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] border border-transparent"
            }`}
          >
            <span className="flex items-center gap-2.5 min-w-0">
              <span
                className={
                  item.active ? "text-indigo-400 dark:text-indigo-300" : "text-[var(--text-muted)]"
                }
              >
                {item.icon}
              </span>
              <span className="truncate">{item.label}</span>
            </span>
            {item.badge}
          </button>
        ))}
      </nav>

      {/* Divider */}
      <div className="mx-3 border-t border-[var(--border-hairline)]" />

      {/* Chats Section Header + Glass Search Input (matches LM Studio) */}
      <div className="relative z-10 px-3 pt-2.5 pb-2 space-y-2">
        <div className="flex items-center justify-between">
          <span className="text-[12px] font-semibold text-[var(--text-secondary)] tracking-tight">
            Chats
          </span>
          <button
            type="button"
            onClick={onNewChat}
            title="New Chat (Ctrl+N)"
            className="h-6 w-6 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] flex items-center justify-center transition-colors"
          >
            <FolderPlus size={13} />
          </button>
        </div>

        <GlassInput
          size="sm"
          value={chatSearch}
          onValueChange={(v) => setChatSearch(v)}
          placeholder="Search chats…"
          clearLabel="Clear search"
          start={<Search size={13} className="opacity-65" />}
          className="w-full"
        />
      </div>

      {/* Scrollable Chat History */}
      <div className="relative z-10 flex-1 min-h-0 overflow-y-auto px-2.5 pb-2 space-y-3">
        {groupedChats.length === 0 ? (
          <div className="px-2.5 py-6 text-center text-[12px] text-[var(--text-faint)]">
            {chatSearch.trim() ? "No matching chats." : "No conversations yet."}
          </div>
        ) : (
          groupedChats.map((group) => (
            <div key={group.bucket}>
              <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--text-faint)]">
                {group.bucket}
              </div>
              <div className="space-y-0.5">
                {group.items.map((chat) => {
                  const isActive =
                    activeView === "chat" && activeChatId === chat.id;
                  const isGenerating = streamingChatIds?.has(chat.id) ?? false;
                  const isEditing = editingId === chat.id;

                  if (isEditing) {
                    return (
                      <div
                        key={chat.id}
                        className="flex items-center gap-1 px-2 py-1 rounded-xl bg-[var(--bg-card)] border border-[var(--accent)]"
                      >
                        <input
                          autoFocus
                          value={editTitle}
                          onChange={(e) => setEditTitle(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") void commitRename(chat.id);
                            if (e.key === "Escape") setEditingId(null);
                          }}
                          className="flex-1 min-w-0 bg-transparent text-[12.5px] text-[var(--text-primary)] outline-none"
                        />
                        <button
                          type="button"
                          onClick={() => void commitRename(chat.id)}
                          className="p-0.5 text-[var(--success)] hover:opacity-80"
                        >
                          <Check size={12} />
                        </button>
                        <button
                          type="button"
                          onClick={() => setEditingId(null)}
                          className="p-0.5 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                        >
                          <X size={12} />
                        </button>
                      </div>
                    );
                  }

                  return (
                    <div
                      key={chat.id}
                      onClick={() => onSelectChat(chat.id)}
                      className={`group flex items-center gap-2 px-2.5 py-1.5 rounded-xl cursor-pointer transition-all ${
                        isActive
                          ? "bg-white/10 dark:bg-white/10 text-[var(--text-primary)] border border-[var(--border-strong)] shadow-[inset_0_1px_0_rgba(255,255,255,0.12)]"
                          : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] border border-transparent"
                      }`}
                    >
                      {isGenerating && (
                        <span
                          title="Generating response…"
                          className="h-1.5 w-1.5 rounded-full bg-indigo-400 animate-pulse shrink-0"
                        />
                      )}
                      <span className="flex-1 truncate text-[12.5px]">
                        {chat.title || "Unnamed Chat"}
                      </span>
                      <div className="hidden group-hover:flex items-center gap-0.5 shrink-0">
                        <button
                          type="button"
                          title="Rename chat"
                          onClick={(e) => {
                            e.stopPropagation();
                            setEditingId(chat.id);
                            setEditTitle(chat.title);
                          }}
                          className="p-1 rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-card)]"
                        >
                          <Pencil size={11} />
                        </button>
                        <button
                          type="button"
                          title="Delete chat"
                          onClick={(e) => {
                            e.stopPropagation();
                            void onDeleteChat(chat.id);
                          }}
                          className="p-1 rounded-md text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--danger-soft)]"
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ))
        )}
      </div>

      {/* Bottom Footer: Liquid Glass Settings & Theme Group (LM Studio bottom-left gear) */}
      <div className="relative z-10 p-2.5 border-t border-[var(--border-hairline)] flex items-center justify-between gap-2">
        <GlassButtonGroup
          aria-label="App settings and appearance"
          size="sm"
          material="clear"
        >
          <GlassButtonGroupItem
            aria-label="Settings"
            title="Settings (Ctrl+,)"
            onClick={() => onSelectView("settings")}
          >
            <Settings
              size={14}
              className={
                activeView === "settings" ? "text-indigo-400" : undefined
              }
            />
          </GlassButtonGroupItem>
          <GlassButtonGroupSeparator />
          <GlassButtonGroupItem
            aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
            title={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
            onClick={onToggleTheme}
          >
            {theme === "dark" ? <Sun size={14} /> : <Moon size={14} />}
          </GlassButtonGroupItem>
        </GlassButtonGroup>

        <span className="text-[11px] font-mono text-[var(--text-faint)] truncate">
          {activeView === "settings" ? "Settings" : "Local · Private"}
        </span>
      </div>
    </aside>
  );
};
