// Typed HTTP + SSE client for Case local daemon (/internal/*)
// Aligned directly with crates/case-core/src/types.rs and crates/case-server/src/routes/internal.rs

export type AccelerationMode = "auto" | "gpu" | "cpu";
export type ThemeMode = "dark" | "light";
export type ComputeBackend = "cuda" | "vulkan" | "metal" | "cpu";
export type FitTier = "comfortable" | "tight" | "too_large";
export type DownloadStatus =
  | "queued"
  | "downloading"
  | "paused"
  | "verifying"
  | "completed"
  | "failed"
  | "cancelled";

export interface AppConfig {
  host: string;
  port: number;
  models_dir: string;
  runtime_dir: string;
  keep_alive_seconds: number;
  acceleration: AccelerationMode;
  gpu_layers: number;
  default_ctx_size: number;
  hf_token?: string | null;
  theme: ThemeMode;
  minimize_to_tray: boolean;
  offline_mode: boolean;
}

export type AppConfigPatch = Partial<AppConfig>;

export interface StorageInfo {
  models_dir: string;
  runtime_dir: string;
  config_path: string;
  free_bytes?: number | null;
  total_bytes?: number | null;
}

export interface SettingsResponse {
  config: AppConfig;
  hf_token_configured?: boolean;
  disk_free_bytes?: number | null;
  storage?: StorageInfo;
  data_dir: string;
  restart_required?: boolean;
  paused_downloads?: string[];
}

export interface GpuInfo {
  name: string;
  vendor: string;
  vram_bytes?: number | null;
  backend: ComputeBackend;
  is_integrated: boolean;
}

export interface HardwareProfile {
  os: string;
  arch: string;
  total_ram_bytes: number;
  available_ram_bytes: number;
  cpu_brand: string;
  cpu_physical_cores: number;
  cpu_logical_cores: number;
  has_avx2: boolean;
  gpus: GpuInfo[];
  recommended_backend: ComputeBackend;
  summary: string;
}

export interface FitEstimate {
  tier: FitTier;
  estimated_ram_bytes: number;
  usable_memory_bytes: number;
  utilization_ratio: number;
  label: string;
  explanation: string;
}

export interface ModelParameters {
  temperature?: number | null;
  top_p?: number | null;
  top_k?: number | null;
  repeat_penalty?: number | null;
  num_ctx?: number | null;
  num_predict?: number | null;
  seed?: number | null;
  stop?: string[];
  mirostat?: number | null;
  mirostat_tau?: number | null;
  mirostat_eta?: number | null;
  presence_penalty?: number | null;
  frequency_penalty?: number | null;
}

export interface ModelRecord {
  id: string;
  display_name: string;
  source: "curated" | "huggingface" | "local" | string;
  hf_repo?: string | null;
  hf_filename?: string | null;
  file_path: string;
  split_files: string[];
  mmproj_path?: string | null;
  file_size_bytes: number;
  sha256?: string | null;
  architecture?: string | null;
  parameter_label?: string | null;
  quantization?: string | null;
  context_length?: number | null;
  capabilities: string[];
  model_card_md?: string | null;
  license?: string | null;
  created_at: string;
}

export interface PresetRecord {
  id: string;
  base_model_id: string;
  system_prompt?: string | null;
  template?: string | null;
  parameters: ModelParameters;
  modelfile_raw?: string | null;
  created_at: string;
  updated_at: string;
}

export interface LoadedModelInfo {
  model_id: string;
  base_model_id: string;
  port: number;
  base_url: string;
  ctx_size: number;
  gpu_layers: number;
  backend: ComputeBackend;
  fallback_warning?: string | null;
  embeddings_mode: boolean;
  has_mmproj: boolean;
  estimated_ram_bytes: number;
  loaded_at: string;
  last_used_at: string;
  expires_at?: string | null;
}

export interface ModelsOverviewResponse {
  models: ModelRecord[];
  presets: PresetRecord[];
  active: LoadedModelInfo | null;
}

export interface MessageMetrics {
  ttft_ms?: number | null;
  tok_per_sec?: number | null;
  prompt_tokens?: number | null;
  eval_tokens?: number | null;
  total_duration_ms?: number | null;
  total_ms?: number | null;
}

export interface ChatRecord {
  id: string;
  title: string;
  model_id: string;
  system_prompt?: string | null;
  params?: ModelParameters | null;
  created_at: string;
  updated_at: string;
}

export interface MessageRecord {
  id: string;
  chat_id: string;
  role: "system" | "user" | "assistant" | string;
  content: string;
  reasoning?: string | null;
  images: string[];
  metrics?: MessageMetrics | null;
  created_at: string;
}

export interface CuratedModel {
  id: string;
  name: string;
  tagline: string;
  category: string;
  hf_repo: string;
  default_quant: string;
  parameter_label: string;
  capabilities: string[];
  approx_size_bytes: number;
  context_length: number;
  fit?: FitEstimate | null;
}

export interface HfModelSummary {
  repo_id: string;
  author: string;
  name: string;
  downloads: number;
  likes: number;
  last_modified?: string | null;
  tags: string[];
  pipeline_tag?: string | null;
  gated: boolean;
  capabilities: string[];
}

export interface HfQuantFile {
  filename: string;
  size_bytes: number;
  sha256?: string | null;
  download_url: string;
}

export interface HfMmprojFile {
  filename: string;
  size_bytes: number;
  sha256?: string | null;
  download_url: string;
  precision: string;
}

export interface HfQuantOption {
  quant: string;
  model_id: string;
  primary_filename: string;
  files: HfQuantFile[];
  is_split: boolean;
  total_size_bytes: number;
  mmproj?: HfMmprojFile | null;
  recommended: boolean;
  fit: FitEstimate;
}

export interface HfModelCard {
  repo_id: string;
  author: string;
  name: string;
  downloads: number;
  likes: number;
  license?: string | null;
  pipeline_tag?: string | null;
  tags: string[];
  gated: boolean;
  capabilities: string[];
  readme_md: string;
  frontmatter?: Record<string, unknown> | null;
  quants: HfQuantOption[];
  mmproj_files: HfMmprojFile[];
  related_gguf_repos?: HfModelSummary[];
  hardware_summary: string;
}

export interface DownloadFileSpec {
  filename: string;
  url: string;
  size_bytes: number;
  sha256?: string | null;
  is_mmproj: boolean;
}

export interface DownloadRecord {
  id: string;
  model_id: string;
  hf_repo: string;
  files: DownloadFileSpec[];
  status: DownloadStatus;
  bytes_downloaded: number;
  bytes_total: number;
  speed_bytes_per_sec: number;
  eta_seconds?: number | null;
  current_file?: string | null;
  error_message?: string | null;
  created_at: string;
  updated_at: string;
}

export interface DownloadEvent {
  download_id: string;
  model_id: string;
  hf_repo: string;
  status: DownloadStatus;
  bytes_downloaded: number;
  bytes_total: number;
  speed_bytes_per_sec: number;
  eta_seconds?: number | null;
  current_file?: string | null;
  phase_message?: string | null;
  error?: string | null;
}

export interface EngineStatus {
  installed: boolean;
  version?: string | null;
  backend?: ComputeBackend | null;
  binary_path?: string | null;
  recommended_backend: ComputeBackend;
  update_available?: string | null;
  installing: boolean;
  last_error?: string | null;
}

export interface EngineInstallProgress {
  stage?: string;
  phase?: string;
  version?: string | null;
  backend?: ComputeBackend | null;
  bytes_downloaded: number;
  bytes_total: number;
  percent?: number;
  message: string;
}

export interface ChatStreamCallbacks {
  onUserMessage?: (msg: MessageRecord) => void;
  onStatus?: (status: { stage: string; model_id: string }) => void;
  onThinking?: (delta: string) => void;
  onContent?: (delta: string) => void;
  onMetrics?: (metrics: MessageMetrics) => void;
  onDone?: (payload: { message: MessageRecord; chat: ChatRecord | null }) => void;
  onError?: (message: string) => void;
}

export interface EngineInstallCallbacks {
  onProgress?: (progress: EngineInstallProgress) => void;
  onDone?: (status: EngineStatus) => void;
  onError?: (message: string) => void;
}

function encodePathSegments(value: string): string {
  return value
    .split("/")
    .map((seg) => encodeURIComponent(seg))
    .join("/");
}

async function parseSseStream(
  response: Response,
  onEvent: (event: string, data: string) => void
): Promise<void> {
  if (!response.body) return;
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";

  const processBlock = (rawBlock: string) => {
    const lines = rawBlock.split(/\r?\n/);
    let eventName = "message";
    const dataLines: string[] = [];
    for (const line of lines) {
      if (!line || line.startsWith(":")) continue;
      if (line.startsWith("event:")) {
        eventName = line.slice(6).trim();
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice(5).trimStart());
      }
    }
    if (dataLines.length > 0) {
      onEvent(eventName, dataLines.join("\n"));
    }
  };

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    const blocks = buffer.split(/\r?\n\r?\n/);
    buffer = blocks.pop() ?? "";
    for (const block of blocks) {
      if (block.trim()) processBlock(block);
    }
  }
  if (buffer.trim()) {
    processBlock(buffer);
  }
}

export class OfflineModeError extends Error {
  readonly code = "offline_mode";

  constructor(message: string) {
    super(message);
    this.name = "OfflineModeError";
  }
}

export function isOfflineModeError(err: unknown): err is OfflineModeError {
  return (
    err instanceof OfflineModeError ||
    (typeof err === "object" &&
      err !== null &&
      "code" in err &&
      (err as { code?: unknown }).code === "offline_mode")
  );
}

export class CaseApiClient {
  private baseUrl: string;

  constructor(baseUrl = "http://127.0.0.1:11435") {
    this.baseUrl = baseUrl.replace(/\/+$/, "");
  }

  setBaseUrl(url: string): void {
    this.baseUrl = url.replace(/\/+$/, "");
  }

  getBaseUrl(): string {
    return this.baseUrl;
  }

  private async request<T>(path: string, init?: RequestInit): Promise<T> {
    const resp = await fetch(`${this.baseUrl}${path}`, {
      ...init,
      headers: {
        "Content-Type": "application/json",
        ...(init?.headers ?? {}),
      },
    });
    if (!resp.ok) {
      let message = `HTTP ${resp.status}`;
      let code: string | undefined;
      try {
        const errBody = (await resp.json()) as {
          error?: string;
          message?: string;
          code?: string;
        };
        message = errBody.error || errBody.message || message;
        code = errBody.code;
      } catch {
        const text = await resp.text().catch(() => "");
        if (text) message = text;
      }
      if (code === "offline_mode") {
        throw new OfflineModeError(message);
      }
      throw new Error(message);
    }
    return (await resp.json()) as T;
  }

  // Health & Version
  async checkHealth(): Promise<boolean> {
    try {
      const resp = await fetch(`${this.baseUrl}/api/version`, {
        signal: AbortSignal.timeout(2500),
      });
      return resp.ok;
    } catch {
      return false;
    }
  }

  // System & Engine
  async getHardware(): Promise<HardwareProfile> {
    return this.request<HardwareProfile>("/internal/system/hardware");
  }

  async getEngineStatus(): Promise<EngineStatus> {
    return this.request<EngineStatus>("/internal/engine/status");
  }

  async installEngine(
    force: boolean,
    callbacks: EngineInstallCallbacks,
    signal?: AbortSignal
  ): Promise<void> {
    const resp = await fetch(`${this.baseUrl}/internal/engine/install`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ force, stream: true }),
      signal,
    });

    if (!resp.ok) {
      let msg = `Engine install failed (${resp.status})`;
      let code: string | undefined;
      try {
        const body = (await resp.json()) as { error?: string; code?: string };
        if (body.error) msg = body.error;
        code = body.code;
      } catch {
        // ignore
      }
      callbacks.onError?.(msg);
      if (code === "offline_mode") {
        throw new OfflineModeError(msg);
      }
      throw new Error(msg);
    }

    const contentType = resp.headers.get("content-type") || "";
    if (!contentType.includes("text/event-stream")) {
      const status = (await resp.json()) as EngineStatus;
      callbacks.onDone?.(status);
      return;
    }

    await parseSseStream(resp, (event, data) => {
      try {
        const parsed = JSON.parse(data);
        if (event === "progress") {
          callbacks.onProgress?.(parsed as EngineInstallProgress);
        } else if (event === "done") {
          callbacks.onDone?.(parsed as EngineStatus);
        } else if (event === "error") {
          callbacks.onError?.(parsed.message || parsed.error || "Engine install error");
        }
      } catch {
        // ignore malformed chunk
      }
    });
  }

  // Hub & Model Cards
  async getCuratedModels(): Promise<CuratedModel[]> {
    const res = await this.request<{ models: CuratedModel[] }>("/internal/hub/curated");
    return res.models ?? [];
  }

  async searchHub(
    query: string,
    sort: "downloads" | "likes" | "lastModified" = "downloads",
    limit = 24
  ): Promise<HfModelSummary[]> {
    const params = new URLSearchParams({
      q: query,
      sort,
      limit: String(limit),
    });
    const res = await this.request<{ models: HfModelSummary[] }>(
      `/internal/hub/search?${params.toString()}`
    );
    return res.models ?? [];
  }

  async getModelCard(repoId: string): Promise<HfModelCard> {
    return this.request<HfModelCard>(
      `/internal/hub/card/${encodePathSegments(repoId)}`
    );
  }

  // Models & Runtime
  async getModelsOverview(): Promise<ModelsOverviewResponse> {
    return this.request<ModelsOverviewResponse>("/internal/models");
  }

  async importLocalModel(payload: {
    file_path: string;
    name?: string;
    mmproj_path?: string;
    copy?: boolean;
  }): Promise<ModelRecord> {
    return this.request<ModelRecord>("/internal/models/import", {
      method: "POST",
      body: JSON.stringify({
        file_path: payload.file_path,
        name: payload.name || undefined,
        mmproj_path: payload.mmproj_path || undefined,
        copy_to_models_dir: payload.copy ?? false,
      }),
    });
  }

  async unloadActiveModel(): Promise<{ unloaded: boolean }> {
    return this.request<{ unloaded: boolean }>("/internal/models/unload", {
      method: "POST",
    });
  }

  async deleteModel(id: string): Promise<{ deleted: boolean; id: string }> {
    return this.request<{ deleted: boolean; id: string }>(
      `/internal/models/${encodePathSegments(id)}`,
      { method: "DELETE" }
    );
  }

  // Downloads
  async listDownloads(): Promise<DownloadRecord[]> {
    const res = await this.request<{ downloads: DownloadRecord[] }>(
      "/internal/downloads"
    );
    return res.downloads ?? [];
  }

  async startDownload(payload: {
    repo: string;
    quant?: string;
    filename?: string;
    mmproj_filename?: string;
    model_id?: string;
    include_mmproj?: boolean;
  }): Promise<DownloadRecord> {
    return this.request<DownloadRecord>("/internal/downloads", {
      method: "POST",
      body: JSON.stringify({
        hf_repo: payload.repo,
        quant: payload.quant,
        filename: payload.filename,
        mmproj_filename: payload.mmproj_filename,
        model_id: payload.model_id,
        include_mmproj: payload.include_mmproj ?? true,
      }),
    });
  }

  async pauseDownload(id: string): Promise<void> {
    await this.request(`/internal/downloads/${encodeURIComponent(id)}/pause`, {
      method: "POST",
    });
  }

  async resumeDownload(id: string): Promise<void> {
    await this.request(`/internal/downloads/${encodeURIComponent(id)}/resume`, {
      method: "POST",
    });
  }

  async cancelDownload(id: string): Promise<void> {
    await this.request(`/internal/downloads/${encodeURIComponent(id)}/cancel`, {
      method: "POST",
    });
  }

  subscribeDownloads(handlers: {
    onSnapshot?: (downloads: DownloadRecord[]) => void;
    onEvent?: (event: DownloadEvent) => void;
    onError?: () => void;
  }): () => void {
    const es = new EventSource(`${this.baseUrl}/internal/downloads/events`);
    es.addEventListener("snapshot", (ev) => {
      try {
        const parsed = JSON.parse((ev as MessageEvent).data) as {
          downloads: DownloadRecord[];
        };
        handlers.onSnapshot?.(parsed.downloads ?? []);
      } catch {
        // ignore
      }
    });
    es.addEventListener("download", (ev) => {
      try {
        const parsed = JSON.parse((ev as MessageEvent).data) as DownloadEvent;
        handlers.onEvent?.(parsed);
      } catch {
        // ignore
      }
    });
    es.onerror = () => {
      handlers.onError?.();
    };
    return () => {
      es.close();
    };
  }

  // Presets
  async listPresets(): Promise<PresetRecord[]> {
    const res = await this.request<{ presets: PresetRecord[] }>("/internal/presets");
    return res.presets ?? [];
  }

  async createPreset(payload: {
    id: string;
    base_model_id?: string;
    system_prompt?: string;
    template?: string;
    parameters?: ModelParameters;
    modelfile?: string;
  }): Promise<PresetRecord> {
    return this.request<PresetRecord>("/internal/presets", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  async updatePreset(
    id: string,
    payload: {
      base_model_id?: string;
      system_prompt?: string;
      template?: string;
      parameters?: ModelParameters;
      modelfile?: string;
    }
  ): Promise<PresetRecord> {
    return this.request<PresetRecord>(
      `/internal/presets/${encodePathSegments(id)}`,
      {
        method: "PUT",
        body: JSON.stringify(payload),
      }
    );
  }

  async deletePreset(id: string): Promise<{ deleted: boolean; id: string }> {
    return this.request<{ deleted: boolean; id: string }>(
      `/internal/presets/${encodePathSegments(id)}`,
      { method: "DELETE" }
    );
  }

  // Chats & Streaming Messages
  async listChats(): Promise<ChatRecord[]> {
    const res = await this.request<{ chats: ChatRecord[] }>("/internal/chats");
    return res.chats ?? [];
  }

  async createChat(payload: {
    title?: string;
    model_id: string;
    system_prompt?: string;
    params?: ModelParameters;
  }): Promise<ChatRecord> {
    return this.request<ChatRecord>("/internal/chats", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  async getChat(id: string): Promise<{ chat: ChatRecord; messages: MessageRecord[] }> {
    return this.request<{ chat: ChatRecord; messages: MessageRecord[] }>(
      `/internal/chats/${encodeURIComponent(id)}`
    );
  }

  async updateChat(
    id: string,
    payload: {
      title?: string;
      model_id?: string;
      system_prompt?: string;
      params?: ModelParameters;
    }
  ): Promise<ChatRecord> {
    return this.request<ChatRecord>(`/internal/chats/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
  }

  async deleteChat(id: string): Promise<{ deleted: boolean; id: string }> {
    return this.request<{ deleted: boolean; id: string }>(
      `/internal/chats/${encodeURIComponent(id)}`,
      { method: "DELETE" }
    );
  }

  async generateChatTitle(id: string): Promise<ChatRecord> {
    return this.request<ChatRecord>(
      `/internal/chats/${encodeURIComponent(id)}/generate-title`,
      { method: "POST" }
    );
  }

  async streamChatMessage(
    chatId: string,
    payload: {
      content: string;
      model_id?: string;
      images?: string[];
      system_prompt?: string;
      params?: ModelParameters;
      regenerate?: boolean;
    },
    callbacks: ChatStreamCallbacks,
    signal?: AbortSignal
  ): Promise<void> {
    const resp = await fetch(
      `${this.baseUrl}/internal/chats/${encodeURIComponent(chatId)}/messages`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
        signal,
      }
    );

    if (!resp.ok) {
      let msg = `Request failed (${resp.status})`;
      try {
        const body = (await resp.json()) as { error?: string };
        if (body.error) msg = body.error;
      } catch {
        // ignore
      }
      callbacks.onError?.(msg);
      throw new Error(msg);
    }

    await parseSseStream(resp, (event, data) => {
      try {
        const parsed = JSON.parse(data);
        switch (event) {
          case "user_message":
            callbacks.onUserMessage?.(parsed as MessageRecord);
            break;
          case "status":
            callbacks.onStatus?.(parsed as { stage: string; model_id: string });
            break;
          case "thinking":
            callbacks.onThinking?.(parsed.delta ?? "");
            break;
          case "content":
            callbacks.onContent?.(parsed.delta ?? "");
            break;
          case "metrics":
            callbacks.onMetrics?.(parsed as MessageMetrics);
            break;
          case "done":
            callbacks.onDone?.(
              parsed as { message: MessageRecord; chat: ChatRecord | null }
            );
            break;
          case "error":
            callbacks.onError?.(parsed.message || parsed.error || "Stream error");
            break;
        }
      } catch {
        // ignore malformed SSE chunk
      }
    });
  }

  // Settings
  async getSettings(): Promise<SettingsResponse> {
    return this.request<SettingsResponse>("/internal/settings");
  }

  async updateSettings(patch: AppConfigPatch): Promise<SettingsResponse> {
    return this.request<SettingsResponse>("/internal/settings", {
      method: "PATCH",
      body: JSON.stringify(patch),
    });
  }
}

export const api = new CaseApiClient();
