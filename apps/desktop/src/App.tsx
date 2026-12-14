import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  api,
  isOfflineModeError,
  type AppConfigPatch,
  type ChatRecord,
  type DownloadRecord,
  type EngineInstallProgress,
  type EngineStatus,
  type HardwareProfile,
  type LoadedModelInfo,
  type MessageRecord,
  type ModelParameters,
  type ModelRecord,
  type PresetRecord,
  type SettingsResponse,
  type ThemeMode,
} from "@/lib/api";
import { formatBytes } from "@/lib/format";
import {
  getDaemonUrl,
  setMinimizeToTrayNative,
  syncTrayStatus,
} from "@/lib/tauri";
import { Titlebar } from "@/components/Titlebar";
import { Sidebar, type AppView } from "@/components/Sidebar";
import { RightInspector } from "@/components/RightInspector";
import { CommandPalette } from "@/components/CommandPalette";
import { EngineBootstrapBanner } from "@/components/EngineBootstrapBanner";
import { PresetModal } from "@/components/PresetModal";
import { ImportModal } from "@/components/ImportModal";
import { OfflineBlockedModal } from "@/components/OfflineBlockedModal";
import { ChatView } from "@/views/ChatView";
import { ServerView } from "@/views/ServerView";
import { ModelsView, type ModelsTab } from "@/views/ModelsView";
import { SettingsView } from "@/views/SettingsView";
import { GlassToaster, toast } from "@/components/liquid-glass/glass-toast";

interface ActiveChatStream {
  controller: AbortController;
  status: string | null;
  streamingThinking: boolean;
  thinkingDurationSec: number | null;
  error: string | null;
  regenerate: boolean;
  tempAssistantId: string;
  userMessage: MessageRecord | null;
  assistantMessage: MessageRecord;
}

function isDefaultChatTitle(title?: string | null): boolean {
  const t = (title || "").trim().toLowerCase();
  return !t || t === "unnamed chat" || t === "new chat";
}

function isTrivialGreeting(text: string): boolean {
  const cleaned = text
    .replace(/[^a-zA-Z0-9\s]/g, "")
    .trim()
    .replace(/\s+/g, " ")
    .toLowerCase();
  return [
    "",
    "hi",
    "hello",
    "hey",
    "yo",
    "sup",
    "hiya",
    "howdy",
    "good morning",
    "good afternoon",
    "good evening",
    "test",
    "ping",
  ].includes(cleaned);
}

export const App: React.FC = () => {
  // Navigation & LM Studio 3-pane layout
  const [activeView, setActiveView] = useState<AppView>("chat");
  const [modelsTab, setModelsTab] = useState<ModelsTab>("installed");
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [offlineModal, setOfflineModal] = useState<{
    mode: "blocked" | "paused_midway";
    actionLabel?: string;
    pausedCount?: number;
  } | null>(null);
  const [offlineSettingsFocusTick, setOfflineSettingsFocusTick] = useState(0);

  // Modals
  const [importModalOpen, setImportModalOpen] = useState(false);
  const [presetModalOpen, setPresetModalOpen] = useState(false);
  const [editingPreset, setEditingPreset] = useState<PresetRecord | null>(null);
  const [presetBaseModel, setPresetBaseModel] = useState<string | undefined>();

  // Daemon & system state
  const [daemonReady, setDaemonReady] = useState(false);
  const [daemonOnline, setDaemonOnline] = useState(false);
  const [settings, setSettings] = useState<SettingsResponse | null>(null);
  const [theme, setTheme] = useState<ThemeMode>("dark");
  const [hardware, setHardware] = useState<HardwareProfile | null>(null);
  const [engineStatus, setEngineStatus] = useState<EngineStatus | null>(null);
  const [engineInstalling, setEngineInstalling] = useState(false);
  const [engineProgress, setEngineProgress] =
    useState<EngineInstallProgress | null>(null);
  const [engineError, setEngineError] = useState<string | null>(null);

  // Models, presets, runtime, downloads
  const [models, setModels] = useState<ModelRecord[]>([]);
  const [presets, setPresets] = useState<PresetRecord[]>([]);
  const [activeModel, setActiveModel] = useState<LoadedModelInfo | null>(null);
  const [unloading, setUnloading] = useState(false);
  const [downloads, setDownloads] = useState<DownloadRecord[]>([]);

  // Chats & per-chat background streaming state
  const [chats, setChats] = useState<ChatRecord[]>([]);
  const [activeChatId, setActiveChatId] = useState<string | null>(null);
  const [activeChat, setActiveChat] = useState<ChatRecord | null>(null);
  const [messages, setMessages] = useState<MessageRecord[]>([]);
  const [selectedModelId, setSelectedModelId] = useState<string>("");
  const [chatParams, setChatParams] = useState<ModelParameters>({});
  const [chatSystemPrompt, setChatSystemPrompt] = useState<string>("");

  const [chatStreams, setChatStreams] = useState<Record<string, ActiveChatStream>>({});
  const [chatErrors, setChatErrors] = useState<Record<string, string>>({});
  const [thinkingDurations, setThinkingDurations] = useState<Record<string, number>>({});
  const [namingChatIds, setNamingChatIds] = useState<Record<string, boolean>>({});

  const activeChatIdRef = useRef<string | null>(null);
  const chatStreamsRef = useRef<Record<string, ActiveChatStream>>({});
  const manuallyRenamedChatsRef = useRef<Set<string>>(new Set());
  const namingInFlightRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    activeChatIdRef.current = activeChatId;
  }, [activeChatId]);

  const updateChatStream = useCallback(
    (
      chatId: string,
      updater: (prev: ActiveChatStream | undefined) => ActiveChatStream | undefined
    ) => {
      setChatStreams((prev) => {
        const nextVal = updater(prev[chatId]);
        if (nextVal === undefined) {
          if (!(chatId in prev)) return prev;
          const copy = { ...prev };
          delete copy[chatId];
          chatStreamsRef.current = copy;
          return copy;
        }
        const next = { ...prev, [chatId]: nextVal };
        chatStreamsRef.current = next;
        return next;
      });
    },
    []
  );

  const activeStream = activeChatId ? chatStreams[activeChatId] ?? null : null;
  const isStreaming = activeStream !== null;
  const streamStatus = activeStream?.status ?? null;
  const streamingThinking = activeStream?.streamingThinking ?? false;
  const thinkingDurationSec =
    activeStream?.thinkingDurationSec ??
    (activeChatId ? thinkingDurations[activeChatId] ?? null : null);
  const streamError =
    activeStream?.error ?? (activeChatId ? chatErrors[activeChatId] ?? null : null);

  const streamingChatIds = useMemo(
    () => new Set(Object.keys(chatStreams)),
    [chatStreams]
  );

  const displayedMessages = useMemo(() => {
    if (!activeStream) return messages;
    const base = [...messages];
    if (
      activeStream.regenerate &&
      base.length > 0 &&
      base[base.length - 1].role === "assistant"
    ) {
      base.pop();
    } else if (
      activeStream.userMessage &&
      !base.some((m) => m.id === activeStream.userMessage!.id)
    ) {
      base.push(activeStream.userMessage);
    }
    base.push(activeStream.assistantMessage);
    return base;
  }, [messages, activeStream]);

  // Apply Dark/Light theme class + data-theme attribute (used by Liquid Glass WebGL2 engine)
  useEffect(() => {
    const root = document.documentElement;
    root.classList.remove("dark", "light");
    root.classList.add(theme);
    root.dataset.theme = theme;
  }, [theme]);

  // Native Desktop Feel & LM Studio / Case keyboard shortcuts
  useEffect(() => {
    const handleContextMenu = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && target.closest("input, textarea, .selectable")) {
        return;
      }
      e.preventDefault();
    };

    const handleGlobalKeys = (e: KeyboardEvent) => {
      const ctrlOrMeta = e.ctrlKey || e.metaKey;

      if (import.meta.env.PROD) {
        if (
          e.key === "F5" ||
          (ctrlOrMeta && ["r", "R", "p", "P", "u", "U"].includes(e.key))
        ) {
          e.preventDefault();
          return;
        }
      }

      const key = e.key.toLowerCase();
      if (ctrlOrMeta && (key === "k" || key === "l")) {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      } else if (ctrlOrMeta && key === "n") {
        e.preventDefault();
        handleNewChat();
      } else if (ctrlOrMeta && e.key === ",") {
        e.preventDefault();
        setActiveView("settings");
      } else if (ctrlOrMeta && key === "b") {
        e.preventDefault();
        setSidebarOpen((v) => !v);
      }
    };

    window.addEventListener("contextmenu", handleContextMenu);
    window.addEventListener("keydown", handleGlobalKeys);
    return () => {
      window.removeEventListener("contextmenu", handleContextMenu);
      window.removeEventListener("keydown", handleGlobalKeys);
    };
  }, []);

  const refreshModelsOverview = useCallback(async () => {
    try {
      const overview = await api.getModelsOverview();
      setModels(overview.models);
      setPresets(overview.presets);
      setActiveModel(overview.active);
      setSelectedModelId((prev) => {
        if (
          prev &&
          (overview.models.some((m) => m.id === prev) ||
            overview.presets.some((p) => p.id === prev))
        ) {
          return prev;
        }
        return (
          overview.active?.model_id ||
          overview.models[0]?.id ||
          overview.presets[0]?.id ||
          ""
        );
      });
    } catch {
      // daemon may still be booting
    }
  }, []);

  const refreshChats = useCallback(async () => {
    try {
      const list = await api.listChats();
      setChats(list);
    } catch {
      // ignore
    }
  }, []);

  useEffect(() => {
    void syncTrayStatus(
      activeModel ? activeModel.model_id : null,
      activeModel ? formatBytes(activeModel.estimated_ram_bytes) : null
    );
  }, [activeModel]);

  useEffect(() => {
    let cancelled = false;

    const init = async () => {
      const url = await getDaemonUrl();
      if (cancelled) return;
      api.setBaseUrl(url);
      setDaemonReady(true);

      const hydrateAll = async () => {
        const ok = await api.checkHealth();
        if (cancelled) return;
        setDaemonOnline(ok);
        if (!ok) return false;

        const [hwRes, engRes, setRes, dlRes] = await Promise.allSettled([
          api.getHardware(),
          api.getEngineStatus(),
          api.getSettings(),
          api.listDownloads(),
        ]);

        if (cancelled) return true;
        if (hwRes.status === "fulfilled") setHardware(hwRes.value);
        if (engRes.status === "fulfilled") setEngineStatus(engRes.value);
        if (setRes.status === "fulfilled") {
          setSettings(setRes.value);
          setTheme(setRes.value.config.theme || "dark");
          void setMinimizeToTrayNative(setRes.value.config.minimize_to_tray);
        }
        if (dlRes.status === "fulfilled") setDownloads(dlRes.value);

        await Promise.all([refreshModelsOverview(), refreshChats()]);
        return true;
      };

      for (let attempt = 0; attempt < 20 && !cancelled; attempt++) {
        const connected = await hydrateAll();
        if (connected) break;
        await new Promise((r) => setTimeout(r, 400));
      }
    };

    void init();
    return () => {
      cancelled = true;
    };
  }, [refreshModelsOverview, refreshChats]);

  useEffect(() => {
    if (!daemonReady) return;
    const timer = window.setInterval(async () => {
      const ok = await api.checkHealth();
      setDaemonOnline(ok);
      if (ok) {
        await refreshModelsOverview();
      }
    }, 5000);
    return () => window.clearInterval(timer);
  }, [daemonReady, refreshModelsOverview]);

  useEffect(() => {
    if (!daemonOnline) return;
    const unsubscribe = api.subscribeDownloads({
      onSnapshot: (list) => setDownloads(list),
      onEvent: (ev) => {
        setDownloads((prev) => {
          const exists = prev.some((d) => d.id === ev.download_id);
          if (!exists) {
            void api.listDownloads().then(setDownloads).catch(() => {});
            return prev;
          }
          return prev.map((d) =>
            d.id === ev.download_id
              ? {
                  ...d,
                  status: ev.status,
                  bytes_downloaded: ev.bytes_downloaded,
                  bytes_total: ev.bytes_total || d.bytes_total,
                  speed_bytes_per_sec: ev.speed_bytes_per_sec,
                  eta_seconds: ev.eta_seconds,
                  current_file: ev.current_file ?? d.current_file,
                  error_message: ev.error ?? d.error_message,
                }
              : d
          );
        });
        if (ev.status === "completed") {
          toast.success("Model download complete");
          void refreshModelsOverview();
        }
      },
    });
    return unsubscribe;
  }, [daemonOnline, refreshModelsOverview]);

  const handleNewChat = () => {
    // Do not abort background chat generations when starting a new chat.
    setActiveChatId(null);
    activeChatIdRef.current = null;
    setActiveChat(null);
    setMessages([]);
    setChatParams({});
    setChatSystemPrompt("");
    setActiveView("chat");
  };

  const handleSelectChat = async (chatId: string) => {
    // Re-clicking the currently open chat (e.g. returning from Settings) preserves live state.
    if (chatId === activeChatIdRef.current) {
      setActiveView("chat");
      return;
    }
    setActiveChatId(chatId);
    activeChatIdRef.current = chatId;
    setActiveView("chat");
    try {
      const data = await api.getChat(chatId);
      if (activeChatIdRef.current !== chatId) return;
      setActiveChat(data.chat);
      setMessages(data.messages);
      if (data.chat.model_id) setSelectedModelId(data.chat.model_id);
      setChatParams(data.chat.params ?? {});
      setChatSystemPrompt(data.chat.system_prompt ?? "");
    } catch (err) {
      setChatErrors((prev) => ({
        ...prev,
        [chatId]: err instanceof Error ? err.message : String(err),
      }));
    }
  };

  const handleAutoNameChat = useCallback(async (chatId: string) => {
    if (namingInFlightRef.current.has(chatId)) return;
    namingInFlightRef.current.add(chatId);
    setNamingChatIds((prev) => ({ ...prev, [chatId]: true }));
    try {
      const updated = await api.generateChatTitle(chatId);
      setChats((prev) => prev.map((c) => (c.id === chatId ? updated : c)));
      if (activeChatIdRef.current === chatId) {
        setActiveChat(updated);
      }
    } catch {
      // ignore background naming errors
    } finally {
      namingInFlightRef.current.delete(chatId);
      setNamingChatIds((prev) => {
        const next = { ...prev };
        delete next[chatId];
        return next;
      });
    }
  }, []);

  const handleRenameChat = async (chatId: string, title: string) => {
    try {
      manuallyRenamedChatsRef.current.add(chatId);
      const updated = await api.updateChat(chatId, { title });
      setChats((prev) => prev.map((c) => (c.id === chatId ? updated : c)));
      if (activeChatIdRef.current === chatId) setActiveChat(updated);
    } catch {
      // ignore
    }
  };

  const handleDeleteChat = async (chatId: string) => {
    try {
      chatStreamsRef.current[chatId]?.controller.abort();
      updateChatStream(chatId, () => undefined);
      await api.deleteChat(chatId);
      setChats((prev) => prev.filter((c) => c.id !== chatId));
      if (activeChatIdRef.current === chatId) {
        handleNewChat();
      }
      toast.info("Chat deleted");
    } catch {
      // ignore
    }
  };

  const streamIntoChat = async (
    chatId: string,
    payload: {
      content: string;
      images?: string[];
      regenerate?: boolean;
    }
  ) => {
    // Abort any prior in-flight stream for this exact chat only.
    chatStreamsRef.current[chatId]?.controller.abort();
    const controller = new AbortController();

    setChatErrors((prev) => {
      if (!(chatId in prev)) return prev;
      const copy = { ...prev };
      delete copy[chatId];
      return copy;
    });

    let thinkingStartedAt: number | null = null;
    let thinkingActive = false;
    let thinkingDurationRecorded = false;
    let persistedUserId: string | null = null;
    let completedChat: ChatRecord | null = null;

    const tempAssistantId = `stream-${Date.now()}`;
    const placeholderAssistant: MessageRecord = {
      id: tempAssistantId,
      chat_id: chatId,
      role: "assistant",
      content: "",
      reasoning: "",
      images: [],
      metrics: null,
      created_at: new Date().toISOString(),
    };

    const optimisticUser: MessageRecord | null = payload.regenerate
      ? null
      : {
          id: `temp-user-${Date.now()}`,
          chat_id: chatId,
          role: "user",
          content: payload.content,
          reasoning: null,
          images: payload.images ?? [],
          metrics: null,
          created_at: new Date().toISOString(),
        };

    updateChatStream(chatId, () => ({
      controller,
      status: "Preparing request…",
      streamingThinking: false,
      thinkingDurationSec: null,
      error: null,
      regenerate: Boolean(payload.regenerate),
      tempAssistantId,
      userMessage: optimisticUser,
      assistantMessage: placeholderAssistant,
    }));

    try {
      await api.streamChatMessage(
        chatId,
        {
          content: payload.content,
          model_id: selectedModelId,
          images: payload.images,
          system_prompt: chatSystemPrompt.trim() || undefined,
          params: Object.keys(chatParams).length > 0 ? chatParams : undefined,
          regenerate: payload.regenerate,
        },
        {
          onUserMessage: (persistedUser) => {
            persistedUserId = persistedUser.id;
            updateChatStream(chatId, (cur) =>
              cur ? { ...cur, userMessage: persistedUser } : cur
            );
            if (activeChatIdRef.current === chatId) {
              setMessages((prev) =>
                prev.some((m) => m.id === persistedUser.id)
                  ? prev
                  : [...prev, persistedUser]
              );
            }
          },
          onStatus: (st) => {
            if (st.stage === "loading_model") {
              updateChatStream(chatId, (cur) =>
                cur ? { ...cur, status: `Loading ${st.model_id}…` } : cur
              );
            } else if (st.stage === "generating") {
              updateChatStream(chatId, (cur) =>
                cur ? { ...cur, status: null } : cur
              );
              void refreshModelsOverview();
            }
          },
          onThinking: (delta) => {
            if (thinkingStartedAt === null) {
              thinkingStartedAt = performance.now();
            }
            thinkingActive = true;
            updateChatStream(chatId, (cur) =>
              cur
                ? {
                    ...cur,
                    status: null,
                    streamingThinking: true,
                    assistantMessage: {
                      ...cur.assistantMessage,
                      reasoning: (cur.assistantMessage.reasoning || "") + delta,
                    },
                  }
                : cur
            );
          },
          onContent: (delta) => {
            let recordedSec: number | undefined;
            if (
              thinkingStartedAt !== null &&
              thinkingActive &&
              !thinkingDurationRecorded
            ) {
              thinkingDurationRecorded = true;
              recordedSec = (performance.now() - thinkingStartedAt) / 1000;
              setThinkingDurations((prev) => ({
                ...prev,
                [chatId]: recordedSec!,
              }));
            }
            thinkingActive = false;
            updateChatStream(chatId, (cur) =>
              cur
                ? {
                    ...cur,
                    status: null,
                    streamingThinking: false,
                    thinkingDurationSec:
                      recordedSec ?? cur.thinkingDurationSec,
                    assistantMessage: {
                      ...cur.assistantMessage,
                      content: cur.assistantMessage.content + delta,
                    },
                  }
                : cur
            );
          },
          onMetrics: (metrics) => {
            updateChatStream(chatId, (cur) =>
              cur
                ? {
                    ...cur,
                    assistantMessage: { ...cur.assistantMessage, metrics },
                  }
                : cur
            );
          },
          onDone: ({ message, chat }) => {
            if (thinkingStartedAt !== null && !thinkingDurationRecorded) {
              thinkingDurationRecorded = true;
              const sec = (performance.now() - thinkingStartedAt) / 1000;
              setThinkingDurations((prev) => ({ ...prev, [chatId]: sec }));
            }
            thinkingActive = false;
            completedChat = chat ?? null;
            updateChatStream(chatId, () => undefined);

            if (activeChatIdRef.current === chatId) {
              setMessages((prev) => {
                const next = payload.regenerate &&
                  prev.length > 0 &&
                  prev[prev.length - 1].role === "assistant"
                  ? prev.slice(0, -1)
                  : [...prev];
                if (
                  optimisticUser &&
                  !persistedUserId &&
                  !next.some((m) => m.id === optimisticUser.id)
                ) {
                  next.push(optimisticUser);
                }
                if (!next.some((m) => m.id === message.id)) {
                  next.push(message);
                }
                return next;
              });
              if (chat) setActiveChat(chat);
            }

            if (chat) {
              setChats((prev) => {
                const rest = prev.filter((c) => c.id !== chat.id);
                return [chat, ...rest];
              });
            }
          },
          onError: (msg) => {
            setChatErrors((prev) => ({ ...prev, [chatId]: msg }));
            updateChatStream(chatId, (cur) =>
              cur ? { ...cur, error: msg } : cur
            );
          },
        },
        controller.signal
      );

      // Automatically name the chat using the active loaded model (like Gemini / ChatGPT).
      if (!manuallyRenamedChatsRef.current.has(chatId)) {
        const latestChat = completedChat as ChatRecord | null;
        const needsInitialTitle =
          !latestChat || isDefaultChatTitle(latestChat.title);
        if (needsInitialTitle) {
          void handleAutoNameChat(chatId);
        } else {
          // If the first turn was just a greeting ("hi") and this turn introduces a real topic,
          // refine the title once on the second user message.
          try {
            const snapshot = await api.getChat(chatId);
            const userMsgs = snapshot.messages.filter(
              (m) => m.role === "user" && m.content.trim().length > 0
            );
            if (
              userMsgs.length === 2 &&
              isTrivialGreeting(userMsgs[0].content) &&
              !isTrivialGreeting(userMsgs[1].content)
            ) {
              void handleAutoNameChat(chatId);
            }
          } catch {
            // ignore
          }
        }
      }
    } catch (err) {
      if ((err as Error).name !== "AbortError") {
        const msg = err instanceof Error ? err.message : String(err);
        setChatErrors((prev) => ({ ...prev, [chatId]: msg }));
      }
    } finally {
      // Only clear if this controller is still the active stream for chatId.
      updateChatStream(chatId, (cur) =>
        cur && cur.controller === controller ? undefined : cur
      );
      void refreshModelsOverview();
    }
  };

  const handleSendMessage = async (content: string, images: string[]) => {
    if (!selectedModelId) return;
    let chatId = activeChatIdRef.current;
    if (!chatId) {
      try {
        const created = await api.createChat({
          title: "Unnamed Chat",
          model_id: selectedModelId,
          system_prompt: chatSystemPrompt.trim() || undefined,
          params: Object.keys(chatParams).length > 0 ? chatParams : undefined,
        });
        chatId = created.id;
        setActiveChatId(created.id);
        activeChatIdRef.current = created.id;
        setActiveChat(created);
        setMessages([]);
        setChats((prev) => [created, ...prev]);
      } catch (err) {
        toast.error(err instanceof Error ? err.message : String(err));
        return;
      }
    }
    await streamIntoChat(chatId, { content, images });
  };

  const handleRegenerate = async () => {
    const chatId = activeChatIdRef.current;
    if (!chatId || chatStreamsRef.current[chatId]) return;
    await streamIntoChat(chatId, { content: "", regenerate: true });
  };

  const handleStopGeneration = () => {
    const chatId = activeChatIdRef.current;
    if (!chatId) return;
    chatStreamsRef.current[chatId]?.controller.abort();
    updateChatStream(chatId, () => undefined);
    // Sync with DB in case partial output was persisted.
    void api
      .getChat(chatId)
      .then((data) => {
        if (activeChatIdRef.current === chatId) {
          setMessages(data.messages);
          setActiveChat(data.chat);
        }
      })
      .catch(() => {});
  };

  const handleInstallEngine = async (force = false) => {
    if (engineInstalling) return;
    if (settings?.config.offline_mode) {
      setOfflineModal({
        mode: "blocked",
        actionLabel: "download the llama.cpp inference engine",
      });
      return;
    }
    setEngineInstalling(true);
    setEngineError(null);
    setEngineProgress({
      bytes_downloaded: 0,
      bytes_total: 0,
      message: "Checking latest llama.cpp release…",
    });

    try {
      await api.installEngine(force, {
        onProgress: (p) => setEngineProgress(p),
        onDone: (st) => {
          setEngineStatus(st);
          setEngineProgress(null);
          toast.success("Inference engine ready");
        },
        onError: (msg) => setEngineError(msg),
      });
      const fresh = await api.getEngineStatus();
      setEngineStatus(fresh);
    } catch (err) {
      if (isOfflineModeError(err)) {
        setEngineError(null);
        setOfflineModal({
          mode: "blocked",
          actionLabel: "download the llama.cpp inference engine",
        });
      } else {
        setEngineError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setEngineInstalling(false);
    }
  };

  const handleUnloadModel = async () => {
    setUnloading(true);
    try {
      await api.unloadActiveModel();
      await refreshModelsOverview();
      toast.info("Model unloaded from memory");
    } finally {
      setUnloading(false);
    }
  };

  const handleOpenOfflineSettings = () => {
    setOfflineModal(null);
    setActiveView("settings");
    setOfflineSettingsFocusTick((n) => n + 1);
  };

  const handleUpdateSettings = async (patch: AppConfigPatch) => {
    const prevOffline = Boolean(settings?.config.offline_mode);
    const updated = await api.updateSettings(patch);
    setSettings(updated);
    if (patch.theme) setTheme(patch.theme);
    if (patch.minimize_to_tray !== undefined) {
      void setMinimizeToTrayNative(patch.minimize_to_tray);
    }
    if (patch.offline_mode !== undefined && patch.offline_mode !== prevOffline) {
      if (patch.offline_mode) {
        const pausedCount =
          (updated.paused_downloads?.length ?? 0) + (engineInstalling ? 1 : 0);
        const latestDownloads = await api.listDownloads().catch(() => null);
        if (latestDownloads) setDownloads(latestDownloads);
        if (pausedCount > 0) {
          setOfflineModal({
            mode: "paused_midway",
            pausedCount,
          });
        } else {
          toast.info("Offline Mode enabled — all internet access blocked");
        }
      } else {
        toast.success("Offline Mode disabled — internet access allowed");
      }
    }
    return updated;
  };

  const handleToggleOfflineMode = () => {
    if (!daemonOnline) return;
    const next = !Boolean(settings?.config.offline_mode);
    void handleUpdateSettings({ offline_mode: next }).catch((err) => {
      toast.error(err instanceof Error ? err.message : String(err));
    });
  };

  const handleToggleTheme = () => {
    const next: ThemeMode = theme === "dark" ? "light" : "dark";
    setTheme(next);
    if (daemonOnline) {
      void handleUpdateSettings({ theme: next }).catch(() => {});
    }
  };

  const handleChatWithModel = (modelId: string) => {
    setSelectedModelId(modelId);
    setActiveView("chat");
  };

  return (
    <div className="h-screen w-screen flex flex-col bg-[var(--bg-canvas)] text-[var(--text-primary)] overflow-hidden">
      {/* LM Studio-inspired Luminous Indigo Native Titlebar */}
      <Titlebar
        activeModel={activeModel}
        unloading={unloading}
        onUnloadModel={() => void handleUnloadModel()}
        onOpenCommandPalette={() => setPaletteOpen(true)}
        daemonOnline={daemonOnline}
        minimizeToTray={settings?.config.minimize_to_tray ?? true}
        offlineMode={Boolean(settings?.config.offline_mode)}
        onToggleOfflineMode={handleToggleOfflineMode}
      />

      {/* First-Run Engine Bootstrap Banner */}
      <EngineBootstrapBanner
        status={engineStatus}
        installing={engineInstalling}
        progress={engineProgress}
        error={engineError}
        onInstall={() => void handleInstallEngine(false)}
      />

      {/* Main 3-Pane LM Studio Workspace */}
      <div className="flex-1 flex min-h-0 overflow-hidden">
        <Sidebar
          open={sidebarOpen}
          onToggleSidebar={() => setSidebarOpen((v) => !v)}
          activeView={activeView}
          modelsTab={modelsTab}
          onSelectView={(v, tab) => {
            if (tab) setModelsTab(tab);
            setActiveView(v);
          }}
          chats={chats}
          activeChatId={activeChatId}
          streamingChatIds={streamingChatIds}
          onNewChat={handleNewChat}
          onSelectChat={(id) => void handleSelectChat(id)}
          onRenameChat={handleRenameChat}
          onDeleteChat={handleDeleteChat}
          downloads={downloads}
          modelCount={models.length + presets.length}
          daemonOnline={daemonOnline}
          engineInstalled={engineStatus ? engineStatus.installed : true}
          onInstallEngine={() => void handleInstallEngine(false)}
          theme={theme}
          onToggleTheme={handleToggleTheme}
        />

        <main className="flex-1 flex min-w-0 min-h-0 overflow-hidden">
          {activeView === "chat" && (
            <>
              <ChatView
                chat={activeChat}
                messages={displayedMessages}
                models={models}
                presets={presets}
                downloads={downloads}
                selectedModelId={selectedModelId}
                onSelectModel={setSelectedModelId}
                onOpenDiscover={() => {
                  setModelsTab("discover");
                  setActiveView("models");
                }}
                onOpenDownloads={() => {
                  setModelsTab("downloads");
                  setActiveView("models");
                }}
                sidebarOpen={sidebarOpen}
                onToggleSidebar={() => setSidebarOpen((v) => !v)}
                inspectorOpen={inspectorOpen}
                onToggleInspector={() => setInspectorOpen((v) => !v)}
                isStreaming={isStreaming}
                streamStatus={streamStatus}
                streamingThinking={streamingThinking}
                thinkingDurationSec={thinkingDurationSec}
                streamError={streamError}
                isNamingChat={Boolean(activeChatId && namingChatIds[activeChatId])}
                onAutoNameChat={
                  activeChatId
                    ? () => void handleAutoNameChat(activeChatId)
                    : undefined
                }
                onSendMessage={(c, imgs) => void handleSendMessage(c, imgs)}
                onRegenerate={() => void handleRegenerate()}
                onStopGeneration={handleStopGeneration}
                engineInstalled={engineStatus ? engineStatus.installed : true}
              />

              {/* LM Studio Collapsible Right Inspector */}
              <RightInspector
                open={inspectorOpen}
                chatId={activeChatId}
                models={models}
                presets={presets}
                selectedModelId={selectedModelId}
                activeModel={activeModel}
                params={chatParams}
                systemPrompt={chatSystemPrompt}
                onSelectModel={setSelectedModelId}
                onChangeParams={setChatParams}
                onChangeSystemPrompt={setChatSystemPrompt}
                onOpenSavePreset={(baseId) => {
                  setEditingPreset(null);
                  setPresetBaseModel(baseId);
                  setPresetModalOpen(true);
                }}
              />
            </>
          )}

          {activeView === "server" && (
            <ServerView
              daemonOnline={daemonOnline}
              activeModel={activeModel}
              unloading={unloading}
              settings={settings}
              hardware={hardware}
              sidebarOpen={sidebarOpen}
              onToggleSidebar={() => setSidebarOpen((v) => !v)}
              onUnloadModel={() => void handleUnloadModel()}
              onUpdateSettings={handleUpdateSettings}
            />
          )}

          {activeView === "models" && (
            <ModelsView
              tab={modelsTab}
              onChangeTab={setModelsTab}
              sidebarOpen={sidebarOpen}
              onToggleSidebar={() => setSidebarOpen((v) => !v)}
              models={models}
              presets={presets}
              activeModel={activeModel}
              downloads={downloads}
              hardware={hardware}
              onChatWithModel={handleChatWithModel}
              onOpenImportModal={() => setImportModalOpen(true)}
              onOpenCreatePreset={(baseId) => {
                setEditingPreset(null);
                setPresetBaseModel(baseId);
                setPresetModalOpen(true);
              }}
              onEditPreset={(preset) => {
                setEditingPreset(preset);
                setPresetBaseModel(preset.base_model_id);
                setPresetModalOpen(true);
              }}
              onDeleteModel={async (id) => {
                await api.deleteModel(id);
                await refreshModelsOverview();
                toast.info(`Deleted ${id}`);
              }}
              onDeletePreset={async (id) => {
                await api.deletePreset(id);
                await refreshModelsOverview();
                toast.info(`Deleted preset ${id}`);
              }}
              onStartDownload={async (payload) => {
                if (settings?.config.offline_mode) {
                  setOfflineModal({
                    mode: "blocked",
                    actionLabel: `download ${payload.model_id || payload.repo}`,
                  });
                  throw new Error("Offline Mode enabled");
                }
                try {
                  const dl = await api.startDownload(payload);
                  setDownloads((prev) => [
                    dl,
                    ...prev.filter((item) => item.id !== dl.id),
                  ]);
                } catch (err) {
                  if (isOfflineModeError(err)) {
                    setOfflineModal({
                      mode: "blocked",
                      actionLabel: `download ${payload.model_id || payload.repo}`,
                    });
                  } else {
                    toast.error(err instanceof Error ? err.message : String(err));
                  }
                  throw err;
                }
              }}
              onPauseDownload={(id) => void api.pauseDownload(id)}
              onResumeDownload={(id) => {
                if (settings?.config.offline_mode) {
                  setOfflineModal({
                    mode: "blocked",
                    actionLabel: "resume this model download",
                  });
                  return;
                }
                void api.resumeDownload(id).catch((err) => {
                  if (isOfflineModeError(err)) {
                    setOfflineModal({
                      mode: "blocked",
                      actionLabel: "resume this model download",
                    });
                  } else {
                    toast.error(err instanceof Error ? err.message : String(err));
                  }
                });
              }}
              onCancelDownload={(id) => void api.cancelDownload(id)}
              offlineMode={Boolean(settings?.config.offline_mode)}
              onOfflineBlocked={(actionLabel) =>
                setOfflineModal({ mode: "blocked", actionLabel })
              }
              onOpenOfflineSettings={handleOpenOfflineSettings}
            />
          )}

          {activeView === "settings" && (
            <SettingsView
              sidebarOpen={sidebarOpen}
              onToggleSidebar={() => setSidebarOpen((v) => !v)}
              settings={settings}
              hardware={hardware}
              engineStatus={engineStatus}
              engineInstalling={engineInstalling}
              engineProgress={engineProgress}
              onUpdateSettings={handleUpdateSettings}
              onInstallOrUpdateEngine={(force) =>
                void handleInstallEngine(force)
              }
              focusOfflineSection={offlineSettingsFocusTick}
            />
          )}
        </main>
      </div>

      {/* Liquid Glass Toasts */}
      <GlassToaster side="bottom" align="end" gather={false} />

      {/* Global Command / Model Switcher Palette (Ctrl+K / Ctrl+L) */}
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        models={models}
        presets={presets}
        activeModel={activeModel}
        selectedModelId={selectedModelId}
        theme={theme}
        onSelectModel={handleChatWithModel}
        onNewChat={handleNewChat}
        onOpenServer={() => setActiveView("server")}
        onOpenModels={(t) => {
          if (t) setModelsTab(t);
          setActiveView("models");
        }}
        onOpenImport={() => setImportModalOpen(true)}
        onOpenSettings={() => setActiveView("settings")}
        onUnloadModel={() => void handleUnloadModel()}
        onToggleTheme={handleToggleTheme}
      />

      {/* Local .gguf Import Modal */}
      <ImportModal
        open={importModalOpen}
        onClose={() => setImportModalOpen(false)}
        onImport={async (payload) => {
          await api.importLocalModel(payload);
          await refreshModelsOverview();
          setModelsTab("installed");
          setActiveView("models");
          toast.success("GGUF model imported");
        }}
      />

      {/* Custom Preset / Modelfile Modal */}
      <PresetModal
        open={presetModalOpen}
        models={models}
        editingPreset={editingPreset}
        initialBaseModelId={presetBaseModel}
        initialParams={editingPreset ? undefined : chatParams}
        initialSystemPrompt={editingPreset ? undefined : chatSystemPrompt}
        onClose={() => setPresetModalOpen(false)}
        onSave={async (payload) => {
          if (payload.isEdit) {
            await api.updatePreset(payload.id, {
              base_model_id: payload.base_model_id,
              system_prompt: payload.system_prompt,
              parameters: payload.parameters,
              modelfile: payload.modelfile,
            });
            toast.success(`Updated preset ${payload.id}`);
          } else {
            await api.createPreset({
              id: payload.id,
              base_model_id: payload.base_model_id,
              system_prompt: payload.system_prompt,
              parameters: payload.parameters,
              modelfile: payload.modelfile,
            });
            toast.success(`Created preset ${payload.id}`);
          }
          await refreshModelsOverview();
        }}
      />

      <OfflineBlockedModal
        open={offlineModal !== null}
        mode={offlineModal?.mode ?? "blocked"}
        actionLabel={offlineModal?.actionLabel}
        pausedCount={offlineModal?.pausedCount}
        onClose={() => setOfflineModal(null)}
        onOpenOfflineSettings={handleOpenOfflineSettings}
        onTurnOnInternet={() => {
          setOfflineModal(null);
          void handleUpdateSettings({ offline_mode: false }).catch((err) => {
            toast.error(err instanceof Error ? err.message : String(err));
          });
        }}
      />
    </div>
  );
};
