use crate::config::ConfigStore;
use crate::gguf::{extract_quant_from_filename, parse_gguf_file};
use crate::hardware::estimate_fit;
use crate::types::{
    CaseError, CuratedModel, HardwareProfile, HfMmprojFile, HfModelCard, HfModelSummary,
    HfQuantFile, HfQuantOption, ImportModelRequest, ModelRecord, Result, StartDownloadRequest,
};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, USER_AGENT};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CURATED_JSON: &str = include_str!("curated_models.json");
const HF_API_BASE: &str = "https://huggingface.co";

/// Client for curated starter models and live Hugging Face Hub GGUF discovery & Model Cards.
pub struct HubClient {
    http: reqwest::Client,
    config_store: Arc<ConfigStore>,
    hardware: Arc<HardwareProfile>,
    curated: Vec<CuratedModel>,
}

impl HubClient {
    pub fn new(config_store: Arc<ConfigStore>, hardware: Arc<HardwareProfile>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent("Case/0.1.0 (https://github.com/case-llm/case)")
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| CaseError::Http(e.to_string()))?;
        let curated: Vec<CuratedModel> = serde_json::from_str(CURATED_JSON)
            .map_err(|e| CaseError::Internal(format!("invalid curated_models.json: {e}")))?;
        Ok(Self {
            http,
            config_store,
            hardware,
            curated,
        })
    }

    /// Return the curated starter catalog with live host RAM Fit estimates attached.
    pub fn curated_models(&self) -> Vec<CuratedModel> {
        let ctx = self.config_store.get().default_ctx_size;
        self.curated
            .iter()
            .cloned()
            .map(|mut m| {
                m.fit = Some(estimate_fit(m.approx_size_bytes, ctx, &self.hardware));
                m
            })
            .collect()
    }

    /// Resolve a CLI/API pull spec (`"qwen3:4b"` or `"owner/repo[:quant]"`) into a download request.
    pub fn resolve_pull_spec(&self, spec: &str) -> Result<StartDownloadRequest> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err(CaseError::InvalidInput("pull spec cannot be empty".into()));
        }

        // 1. Check curated aliases (case-insensitive)
        let lower = trimmed.to_ascii_lowercase();
        if let Some(c) = self
            .curated
            .iter()
            .find(|c| c.id.to_ascii_lowercase() == lower)
        {
            return Ok(StartDownloadRequest {
                hf_repo: c.hf_repo.clone(),
                quant: Some(c.default_quant.clone()),
                model_id: Some(c.id.clone()),
                filename: None,
                mmproj_filename: None,
                include_mmproj: Some(true),
            });
        }

        // 2. Parse `owner/repo[:quant]`
        if trimmed.contains('/') {
            let (repo, quant) = match trimmed.split_once(':') {
                Some((r, q)) if !q.trim().is_empty() => (r.trim(), Some(q.trim().to_string())),
                _ => (trimmed, None),
            };
            if !is_valid_hf_repo_id(repo) {
                return Err(CaseError::InvalidInput(format!(
                    "invalid Hugging Face repository '{repo}' (expected 'owner/repo')"
                )));
            }
            return Ok(StartDownloadRequest {
                hf_repo: repo.to_string(),
                quant,
                model_id: None,
                filename: None,
                mmproj_filename: None,
                include_mmproj: Some(true),
            });
        }

        Err(CaseError::NotFound(format!(
            "unknown model alias '{trimmed}'. Pass a curated alias (e.g. 'qwen3:4b') or a Hugging Face repo ('owner/repo[:quant]')."
        )))
    }

    /// Search Hugging Face Hub for GGUF repositories.
    pub async fn search_models(
        &self,
        query: &str,
        sort: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<HfModelSummary>> {
        self.config_store
            .require_online("search Hugging Face Hub")?;
        let limit = limit.unwrap_or(20).clamp(1, 50);
        let sort_field = match sort.unwrap_or("downloads") {
            "likes" => "likes",
            "lastModified" | "recent" => "lastModified",
            "trending" => "trendingScore",
            _ => "downloads",
        };

        let mut url = url::Url::parse(&format!("{HF_API_BASE}/api/models"))
            .map_err(|e| CaseError::Http(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("filter", "gguf");
            if !query.trim().is_empty() {
                pairs.append_pair("search", query.trim());
            }
            pairs.append_pair("sort", sort_field);
            pairs.append_pair("direction", "-1");
            pairs.append_pair("limit", &limit.to_string());
        }

        let resp = self
            .http
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| CaseError::Http(format!("HF search failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(CaseError::Http(format!(
                "HF search returned HTTP {}",
                resp.status()
            )));
        }

        let raw: Vec<HfApiSearchModel> = resp
            .json()
            .await
            .map_err(|e| CaseError::Http(format!("failed to parse HF search response: {e}")))?;

        Ok(raw.into_iter().map(into_summary).collect())
    }

    /// Fetch full Hugging Face Model Card metadata, raw Markdown README, grouped GGUF quants,
    /// split shards, companion `mmproj` projectors, and per-quant hardware Fit estimates.
    pub async fn get_model_card(&self, repo_id: &str) -> Result<HfModelCard> {
        self.config_store
            .require_online("fetch Hugging Face model card")?;
        let repo_id = repo_id.trim();
        if !is_valid_hf_repo_id(repo_id) {
            return Err(CaseError::InvalidInput(format!(
                "invalid Hugging Face repo '{repo_id}' (expected 'owner/repo')"
            )));
        }

        let headers = self.auth_headers();
        let meta_url = format!("{HF_API_BASE}/api/models/{repo_id}?blobs=true");
        let readme_url = format!("{HF_API_BASE}/{repo_id}/raw/main/README.md");

        let meta_fut = self.http.get(&meta_url).headers(headers.clone()).send();
        let readme_fut = self.http.get(&readme_url).headers(headers).send();

        let (meta_res, readme_res) = tokio::join!(meta_fut, readme_fut);
        let meta_resp =
            meta_res.map_err(|e| CaseError::Http(format!("HF model card fetch failed: {e}")))?;

        if meta_resp.status().as_u16() == 404 {
            return Err(CaseError::NotFound(format!(
                "Hugging Face repository '{repo_id}' not found"
            )));
        }
        if meta_resp.status().as_u16() == 401 || meta_resp.status().as_u16() == 403 {
            return Err(CaseError::Http(format!(
                "Repository '{repo_id}' is gated or requires a Hugging Face access token in Settings"
            )));
        }
        if !meta_resp.status().is_success() {
            return Err(CaseError::Http(format!(
                "HF model card returned HTTP {}",
                meta_resp.status()
            )));
        }

        let api_model: HfApiModelDetail = meta_resp
            .json()
            .await
            .map_err(|e| CaseError::Http(format!("failed to parse HF model detail: {e}")))?;

        let raw_readme = match readme_res {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
            _ => String::new(),
        };

        let (frontmatter, readme_md) = strip_and_parse_frontmatter(&raw_readme);

        let (author, name) = split_repo_id(repo_id);
        let tags = api_model.tags.unwrap_or_default();
        let license = api_model
            .card_data
            .as_ref()
            .and_then(|c| c.get("license"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                tags.iter()
                    .find_map(|t| t.strip_prefix("license:").map(|s| s.to_string()))
            })
            .or_else(|| {
                frontmatter
                    .as_ref()
                    .and_then(|f| f.get("license"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            });

        let siblings = api_model.siblings.unwrap_or_default();
        let ctx_size = self.config_store.get().default_ctx_size;
        let (gguf_quants, mmproj_files) =
            parse_gguf_siblings(repo_id, &siblings, ctx_size, &self.hardware);

        let has_gguf = !gguf_quants.is_empty();
        let quants = if has_gguf {
            gguf_quants
        } else {
            parse_non_gguf_siblings(repo_id, &siblings, ctx_size, &self.hardware)
        };

        let related_gguf_repos = if !has_gguf {
            self.find_related_gguf_repos(repo_id, &name).await
        } else {
            Vec::new()
        };

        let mut capabilities = infer_hf_capabilities(
            repo_id,
            &tags,
            api_model.pipeline_tag.as_deref(),
            !mmproj_files.is_empty(),
        );
        capabilities.sort();
        capabilities.dedup();

        let gated = match api_model.gated {
            Some(serde_json::Value::Bool(b)) => b,
            Some(serde_json::Value::String(ref s)) => !s.eq_ignore_ascii_case("false"),
            _ => false,
        };

        Ok(HfModelCard {
            repo_id: repo_id.to_string(),
            author,
            name,
            downloads: api_model.downloads.unwrap_or(0),
            likes: api_model.likes.unwrap_or(0),
            license,
            pipeline_tag: api_model.pipeline_tag,
            tags,
            gated,
            capabilities,
            readme_md,
            frontmatter,
            quants,
            mmproj_files,
            related_gguf_repos,
            hardware_summary: self.hardware.summary.clone(),
        })
    }

    /// When a base Hugging Face repository hosts only non-GGUF weights (e.g. Safetensors),
    /// search the Hub for community or official GGUF quantization repositories of the same model.
    async fn find_related_gguf_repos(
        &self,
        repo_id: &str,
        model_name: &str,
    ) -> Vec<HfModelSummary> {
        if self.config_store.is_offline() {
            return Vec::new();
        }
        let mut matches = match self
            .search_models(model_name, Some("downloads"), Some(12))
            .await
        {
            Ok(candidates) => filter_related_gguf_repos(repo_id, model_name, candidates),
            Err(_) => Vec::new(),
        };

        if matches.is_empty() {
            let cleaned = strip_non_gguf_weight_suffix(model_name);
            if !cleaned.is_empty() && !cleaned.eq_ignore_ascii_case(model_name) {
                if let Ok(candidates) = self
                    .search_models(&cleaned, Some("downloads"), Some(12))
                    .await
                {
                    matches = filter_related_gguf_repos(repo_id, &cleaned, candidates);
                }
            }
        }

        matches.truncate(8);
        matches
    }

    fn auth_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static("Case/0.1.0"));
        if let Some(token) = self.config_store.get().hf_token {
            if let Ok(val) = HeaderValue::from_str(&format!("Bearer {token}")) {
                headers.insert(AUTHORIZATION, val);
            }
        }
        headers
    }
}

/// Group sibling `.gguf` files into quant options, merging split shards and pairing `mmproj`.
pub fn parse_gguf_siblings(
    repo_id: &str,
    siblings: &[HfSibling],
    ctx_size: u32,
    hardware: &HardwareProfile,
) -> (Vec<HfQuantOption>, Vec<HfMmprojFile>) {
    let split_re =
        Regex::new(r"(?i)^(.+)-(\d{5})-of-(\d{5})\.gguf$").expect("valid split gguf regex");

    let mut mmproj_files: Vec<HfMmprojFile> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<(u32, HfQuantFile)>> = BTreeMap::new();

    for sib in siblings {
        let fname = &sib.rfilename;
        if !fname.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let size_bytes = sib
            .lfs
            .as_ref()
            .and_then(|l| l.size)
            .or(sib.size)
            .unwrap_or(0);
        let sha256 = sib.lfs.as_ref().and_then(|l| l.sha256());
        let download_url = format!("{HF_API_BASE}/{repo_id}/resolve/main/{fname}");

        let lower = fname.to_ascii_lowercase();
        if lower.contains("mmproj") {
            let precision = if lower.contains("bf16") {
                "BF16"
            } else if lower.contains("f16") {
                "F16"
            } else if lower.contains("q8_0") {
                "Q8_0"
            } else if lower.contains("f32") {
                "F32"
            } else {
                "F16"
            }
            .to_string();

            mmproj_files.push(HfMmprojFile {
                filename: fname.clone(),
                size_bytes,
                sha256,
                download_url,
                precision,
            });
            continue;
        }

        let qfile = HfQuantFile {
            filename: fname.clone(),
            size_bytes,
            sha256,
            download_url,
        };

        if let Some(caps) = split_re.captures(fname) {
            let base_key = caps[1].to_string();
            let shard_idx: u32 = caps[2].parse().unwrap_or(1);
            grouped.entry(base_key).or_default().push((shard_idx, qfile));
        } else {
            grouped.entry(fname.clone()).or_default().push((1, qfile));
        }
    }

    // Prefer F16 -> BF16 -> Q8_0 -> first available mmproj
    let default_mmproj = mmproj_files
        .iter()
        .find(|m| m.precision == "F16")
        .or_else(|| mmproj_files.iter().find(|m| m.precision == "BF16"))
        .or_else(|| mmproj_files.iter().find(|m| m.precision == "Q8_0"))
        .or_else(|| mmproj_files.first())
        .cloned();

    let (_, repo_short) = split_repo_id(repo_id);
    let slug_base = sanitize_model_slug(&repo_short);

    let mut quants: Vec<HfQuantOption> = Vec::new();
    for (_group_key, mut parts) in grouped {
        parts.sort_by_key(|(idx, _)| *idx);
        let files: Vec<HfQuantFile> = parts.into_iter().map(|(_, f)| f).collect();
        let primary_filename = files[0].filename.clone();
        let is_split = files.len() > 1;
        let total_size_bytes: u64 = files.iter().map(|f| f.size_bytes).sum();

        let quant = extract_quant_from_filename(&primary_filename)
            .unwrap_or_else(|| "GGUF".to_string());
        let model_id = format!("{}:{}", slug_base, quant.to_ascii_lowercase());

        let mmproj_bytes = default_mmproj.as_ref().map(|m| m.size_bytes).unwrap_or(0);
        let fit = estimate_fit(total_size_bytes + mmproj_bytes, ctx_size, hardware);

        quants.push(HfQuantOption {
            quant,
            model_id,
            primary_filename,
            files,
            is_split,
            total_size_bytes,
            mmproj: default_mmproj.clone(),
            recommended: false,
            fit,
        });
    }

    quants.sort_by_key(|q| q.total_size_bytes);

    // Mark recommended quant: prefer Q4_K_M, else Q4_K_S, else Q5_K_M, else Q8_0, else first
    let rec_idx = quants
        .iter()
        .position(|q| q.quant.eq_ignore_ascii_case("Q4_K_M"))
        .or_else(|| quants.iter().position(|q| q.quant.eq_ignore_ascii_case("UD-Q4_K_XL")))
        .or_else(|| quants.iter().position(|q| q.quant.eq_ignore_ascii_case("Q4_K_S")))
        .or_else(|| quants.iter().position(|q| q.quant.eq_ignore_ascii_case("Q5_K_M")))
        .or_else(|| quants.iter().position(|q| q.quant.eq_ignore_ascii_case("Q8_0")))
        .or(if quants.is_empty() { None } else { Some(0) });

    if let Some(i) = rec_idx {
        quants[i].recommended = true;
    }

    (quants, mmproj_files)
}

/// Build downloadable variants for Hugging Face repositories that do not contain `.gguf` files
/// (e.g. Safetensors, PyTorch, ONNX, or generic model repos) so users can always download them
/// regardless of format or local hardware fit.
pub fn parse_non_gguf_siblings(
    repo_id: &str,
    siblings: &[HfSibling],
    ctx_size: u32,
    hardware: &HardwareProfile,
) -> Vec<HfQuantOption> {
    let make_file = |sib: &HfSibling| HfQuantFile {
        filename: sib.rfilename.clone(),
        size_bytes: sib
            .lfs
            .as_ref()
            .and_then(|l| l.size)
            .or(sib.size)
            .unwrap_or(0),
        sha256: sib.lfs.as_ref().and_then(|l| l.sha256()),
        download_url: format!("{HF_API_BASE}/{repo_id}/resolve/main/{}", sib.rfilename),
    };

    let mut safetensors: Vec<HfQuantFile> = Vec::new();
    let mut onnx_files: Vec<HfQuantFile> = Vec::new();
    let mut pytorch_files: Vec<HfQuantFile> = Vec::new();
    let mut support_files: Vec<HfQuantFile> = Vec::new();
    let mut all_files: Vec<HfQuantFile> = Vec::new();

    for sib in siblings {
        let fname = &sib.rfilename;
        let lower = fname.to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower);

        if base.starts_with('.') {
            continue;
        }

        let qf = make_file(sib);
        all_files.push(qf.clone());

        if lower.ends_with(".safetensors") {
            safetensors.push(qf);
        } else if lower.ends_with(".onnx") || lower.ends_with(".onnx_data") {
            onnx_files.push(qf);
        } else if lower.ends_with(".pt")
            || lower.ends_with(".pth")
            || (lower.ends_with(".bin")
                && (base.contains("model")
                    || base.contains("pytorch")
                    || base.contains("consolidated")
                    || base.contains("adapter")
                    || base.contains("weights")))
        {
            pytorch_files.push(qf);
        } else if base.ends_with(".json")
            || base.ends_with(".jinja")
            || base.ends_with(".py")
            || base == "tokenizer.model"
            || base == "spiece.model"
            || base == "merges.txt"
            || base == "vocab.txt"
            || base == "sentencepiece.bpe.model"
        {
            support_files.push(qf);
        }
    }

    let (_, repo_short) = split_repo_id(repo_id);
    let slug_base = sanitize_model_slug(&repo_short);
    let mut options: Vec<HfQuantOption> = Vec::new();

    let push_bundle = |options: &mut Vec<HfQuantOption>,
                       label: &str,
                       mut primary_files: Vec<HfQuantFile>,
                       extra: &[HfQuantFile]| {
        if primary_files.is_empty() {
            return;
        }
        primary_files.sort_by(|a, b| a.filename.cmp(&b.filename));
        let primary_filename = primary_files[0].filename.clone();
        let is_split = primary_files.len() > 1;

        let mut files = primary_files;
        for s in extra {
            if !files.iter().any(|f| f.filename == s.filename) {
                files.push(s.clone());
            }
        }

        let total_size_bytes: u64 = files.iter().map(|f| f.size_bytes).sum();
        let model_id = format!("{}:{}", slug_base, label.to_ascii_lowercase());
        let fit = estimate_fit(total_size_bytes, ctx_size, hardware);

        options.push(HfQuantOption {
            quant: label.to_string(),
            model_id,
            primary_filename,
            files,
            is_split,
            total_size_bytes,
            mmproj: None,
            recommended: false,
            fit,
        });
    };

    push_bundle(&mut options, "SAFETENSORS", safetensors, &support_files);
    push_bundle(&mut options, "ONNX", onnx_files, &support_files);
    push_bundle(&mut options, "PYTORCH", pytorch_files, &support_files);

    if options.is_empty() && !all_files.is_empty() {
        all_files.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.filename.cmp(&b.filename)));
        let primary_filename = all_files[0].filename.clone();
        let is_split = all_files.len() > 1;
        let total_size_bytes: u64 = all_files.iter().map(|f| f.size_bytes).sum();
        let model_id = format!("{slug_base}:files");
        let fit = estimate_fit(total_size_bytes, ctx_size, hardware);
        options.push(HfQuantOption {
            quant: "FILES".to_string(),
            model_id,
            primary_filename,
            files: all_files,
            is_split,
            total_size_bytes,
            mmproj: None,
            recommended: true,
            fit,
        });
    } else if let Some(first) = options.first_mut() {
        first.recommended = true;
    }

    options
}

/// Import a local `.gguf` file (copying into `models_dir` or referencing in-place)
/// with automatic GGUF header parsing, split shard detection, and sibling `mmproj` discovery.
pub async fn import_local_gguf(models_dir: &Path, req: ImportModelRequest) -> Result<ModelRecord> {
    let src_path = PathBuf::from(&req.file_path);
    if !src_path.exists() || !src_path.is_file() {
        return Err(CaseError::NotFound(format!(
            "GGUF file not found: {}",
            req.file_path
        )));
    }
    if src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| !e.eq_ignore_ascii_case("gguf"))
        .unwrap_or(true)
    {
        return Err(CaseError::InvalidInput(
            "only .gguf files can be imported".into(),
        ));
    }

    let meta = parse_gguf_file(&src_path)?;
    if meta.is_mmproj {
        return Err(CaseError::InvalidInput(
            "selected file is a vision projector (mmproj), not a base language model; select the main .gguf and attach this file as mmproj".into(),
        ));
    }

    // Detect split shards if this is shard 1 of a split GGUF
    let mut split_sources: Vec<PathBuf> = vec![src_path.clone()];
    if let (Some(parent), Some(fname)) = (src_path.parent(), src_path.file_name().and_then(|s| s.to_str())) {
        let split_re = Regex::new(r"(?i)^(.+)-(\d{5})-of-(\d{5})\.gguf$").unwrap();
        if let Some(caps) = split_re.captures(fname) {
            let prefix = &caps[1];
            let total_shards: u32 = caps[3].parse().unwrap_or(1);
            if total_shards > 1 {
                let mut shards = Vec::new();
                for i in 1..=total_shards {
                    let shard_name = format!("{prefix}-{i:05}-of-{total_shards:05}.gguf");
                    let shard_path = parent.join(shard_name);
                    if shard_path.exists() {
                        shards.push(shard_path);
                    }
                }
                if !shards.is_empty() {
                    split_sources = shards;
                }
            }
        }
    }

    // Resolve optional or auto-detected sibling mmproj
    let mmproj_src: Option<PathBuf> = if let Some(mm) = req.mmproj_path.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(&mm);
        if !p.exists() || !p.is_file() {
            return Err(CaseError::NotFound(format!("mmproj file not found: {mm}")));
        }
        if p.extension()
            .and_then(|e| e.to_str())
            .map(|e| !e.eq_ignore_ascii_case("gguf"))
            .unwrap_or(true)
        {
            return Err(CaseError::InvalidInput(
                "mmproj file must have a .gguf extension".into(),
            ));
        }
        if p.file_name().is_none() {
            return Err(CaseError::InvalidInput(format!(
                "invalid mmproj file path: {mm}"
            )));
        }
        parse_gguf_file(&p)?;
        Some(p)
    } else if meta.capabilities.iter().any(|c| c == "vision") {
        src_path.parent().and_then(|dir| {
            std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("mmproj") && name.ends_with(".gguf") {
                    Some(entry.path())
                } else {
                    None
                }
            })
        })
    } else {
        None
    };

    let stem = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("local-model");
    let quant_str = meta
        .quantization
        .clone()
        .or_else(|| extract_quant_from_filename(stem));
    let model_id = req.name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
        let base = sanitize_model_slug(stem);
        match &quant_str {
            Some(q) if !base.ends_with(&q.to_ascii_lowercase()) => {
                format!("{}:{}", base, q.to_ascii_lowercase())
            }
            _ => format!("{base}:local"),
        }
    });

    let display_name = req
        .display_name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| meta.name.clone())
        .unwrap_or_else(|| stem.to_string());

    let (final_primary, final_splits, final_mmproj) = if req.copy_to_models_dir {
        let target_dir = models_dir.join("local").join(sanitize_path_segment(&model_id));
        tokio::fs::create_dir_all(&target_dir).await?;

        let mut copied_splits = Vec::new();
        for s in &split_sources {
            let fname = s.file_name().ok_or_else(|| {
                CaseError::InvalidInput(format!("invalid source file path: {}", s.display()))
            })?;
            let dst = target_dir.join(fname);
            if s != &dst {
                tokio::fs::copy(s, &dst).await?;
            }
            copied_splits.push(dst);
        }
        let copied_mmproj = match &mmproj_src {
            Some(mm) => {
                let fname = mm.file_name().ok_or_else(|| {
                    CaseError::InvalidInput(format!("invalid mmproj file path: {}", mm.display()))
                })?;
                let dst = target_dir.join(fname);
                if mm != &dst {
                    tokio::fs::copy(mm, &dst).await?;
                }
                Some(dst)
            }
            None => None,
        };
        let primary = copied_splits[0].clone();
        (primary, copied_splits, copied_mmproj)
    } else {
        (split_sources[0].clone(), split_sources, mmproj_src)
    };

    let mut total_size: u64 = 0;
    for p in &final_splits {
        total_size += std::fs::metadata(p)?.len();
    }
    if let Some(mm) = &final_mmproj {
        total_size += std::fs::metadata(mm)?.len();
    }

    let mut capabilities = meta.capabilities;
    if final_mmproj.is_some() && !capabilities.iter().any(|c| c == "vision") {
        capabilities.push("vision".to_string());
    }

    let split_strings: Vec<String> = if final_splits.len() > 1 {
        final_splits
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    } else {
        Vec::new()
    };

    Ok(ModelRecord {
        id: model_id,
        display_name,
        source: "local".to_string(),
        hf_repo: None,
        hf_filename: src_path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string()),
        file_path: final_primary.to_string_lossy().to_string(),
        split_files: split_strings,
        mmproj_path: final_mmproj.map(|p| p.to_string_lossy().to_string()),
        file_size_bytes: total_size,
        sha256: None,
        architecture: meta.architecture,
        parameter_label: meta.size_label,
        quantization: quant_str,
        context_length: meta.context_length.map(|v| v as u32),
        capabilities,
        model_card_md: None,
        license: None,
        created_at: chrono::Utc::now().to_rfc3339(),
    })
}

/// Strip YAML frontmatter (`---\n...\n---`) from a Markdown README and parse simple key/value metadata.
pub fn strip_and_parse_frontmatter(raw: &str) -> (Option<serde_json::Value>, String) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    if !trimmed.starts_with("---") {
        return (None, raw.to_string());
    }
    let after_open = &trimmed[3..];
    let after_newline = if let Some(s) = after_open.strip_prefix("\r\n") {
        s
    } else if let Some(s) = after_open.strip_prefix('\n') {
        s
    } else {
        return (None, raw.to_string());
    };

    let mut yaml_lines = Vec::new();
    let mut body_start_offset = None;
    let mut offset = 0usize;
    for line in after_newline.split_inclusive('\n') {
        let clean = line.trim_end_matches(['\r', '\n']).trim();
        offset += line.len();
        if clean == "---" || clean == "..." {
            body_start_offset = Some(offset);
            break;
        }
        yaml_lines.push(line.trim_end_matches(['\r', '\n']));
    }

    let Some(end_offset) = body_start_offset else {
        return (None, raw.to_string());
    };

    let mut map = serde_json::Map::new();
    let mut current_list_key: Option<String> = None;
    let mut current_list: Vec<serde_json::Value> = Vec::new();

    for line in yaml_lines {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(item) = t.strip_prefix("- ") {
            if current_list_key.is_some() {
                current_list.push(serde_json::Value::String(
                    item.trim().trim_matches(['"', '\'']).to_string(),
                ));
            }
            continue;
        }
        if let Some(k) = current_list_key.take() {
            map.insert(k, serde_json::Value::Array(std::mem::take(&mut current_list)));
        }
        if let Some((k, v)) = t.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim();
            if val.is_empty() {
                current_list_key = Some(key);
            } else if val.starts_with('[') && val.ends_with(']') {
                let items: Vec<serde_json::Value> = val[1..val.len() - 1]
                    .split(',')
                    .map(|s| s.trim().trim_matches(['"', '\'']).to_string())
                    .filter(|s| !s.is_empty())
                    .map(serde_json::Value::String)
                    .collect();
                map.insert(key, serde_json::Value::Array(items));
            } else {
                map.insert(
                    key,
                    serde_json::Value::String(val.trim_matches(['"', '\'']).to_string()),
                );
            }
        }
    }
    if let Some(k) = current_list_key.take() {
        map.insert(k, serde_json::Value::Array(current_list));
    }

    let body = after_newline[end_offset..].trim_start().to_string();
    let fm = if map.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(map))
    };
    (fm, body)
}

pub fn sanitize_model_slug(raw: &str) -> String {
    let cleaned = raw
        .trim()
        .trim_end_matches("-GGUF")
        .trim_end_matches("-gguf")
        .trim_end_matches("_GGUF")
        .trim_end_matches("_gguf")
        .to_ascii_lowercase();
    let mut out = String::with_capacity(cleaned.len());
    let mut prev_dash = false;
    for ch in cleaned.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Validate that `repo_id` is a safe `owner/repo` Hugging Face identifier.
pub fn is_valid_hf_repo_id(repo_id: &str) -> bool {
    let mut parts = repo_id.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let valid_seg = |s: &str| -> bool {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    };
    valid_seg(owner) && valid_seg(name)
}

pub fn sanitize_path_segment(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    while s.contains("..") {
        s = s.replace("..", ".");
    }
    let trimmed = s.trim_start_matches('.');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "model".to_string()
    } else {
        trimmed.to_string()
    }
}

fn split_repo_id(repo_id: &str) -> (String, String) {
    match repo_id.split_once('/') {
        Some((a, n)) => (a.to_string(), n.to_string()),
        None => ("".to_string(), repo_id.to_string()),
    }
}

fn normalize_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn strip_non_gguf_weight_suffix(name: &str) -> String {
    let suffixes = [
        "-fp8", "_fp8", "-bf16", "_bf16", "-fp16", "_fp16", "-awq", "_awq", "-gptq", "_gptq",
        "-exl2", "_exl2", "-mlx", "_mlx", "-hf", "_hf",
    ];
    let lower = name.to_ascii_lowercase();
    for suffix in suffixes {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    name.replace('_', "-")
}

/// Filter and rank candidate Hugging Face GGUF repositories that correspond to a base model.
pub fn filter_related_gguf_repos(
    source_repo_id: &str,
    model_name: &str,
    candidates: Vec<HfModelSummary>,
) -> Vec<HfModelSummary> {
    let (source_author, _) = split_repo_id(source_repo_id);
    let model_norm = normalize_alnum(model_name);
    let model_tokens: Vec<String> = model_name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_ascii_lowercase())
        .collect();

    let mut filtered: Vec<HfModelSummary> = candidates
        .into_iter()
        .filter(|cand| {
            if cand.repo_id.eq_ignore_ascii_case(source_repo_id) {
                return false;
            }
            let cand_name_norm = normalize_alnum(&cand.name);
            if !model_norm.is_empty() && cand_name_norm.contains(&model_norm) {
                return true;
            }
            if !model_tokens.is_empty() {
                let cand_lower = cand.repo_id.to_ascii_lowercase();
                if model_tokens.iter().all(|tok| cand_lower.contains(tok)) {
                    return true;
                }
            }
            false
        })
        .collect();

    // Promote official same-author GGUF repos first, then sort by downloads descending.
    filtered.sort_by(|a, b| {
        let a_official = !source_author.is_empty() && a.author.eq_ignore_ascii_case(&source_author);
        let b_official = !source_author.is_empty() && b.author.eq_ignore_ascii_case(&source_author);
        b_official
            .cmp(&a_official)
            .then_with(|| b.downloads.cmp(&a.downloads))
            .then_with(|| b.likes.cmp(&a.likes))
    });

    filtered
}

fn infer_hf_capabilities(
    repo_id: &str,
    tags: &[String],
    pipeline_tag: Option<&str>,
    has_mmproj: bool,
) -> Vec<String> {
    let mut caps = Vec::new();
    let lower_repo = repo_id.to_ascii_lowercase();
    let tags_lower: Vec<String> = tags.iter().map(|t| t.to_ascii_lowercase()).collect();

    let is_embed = pipeline_tag == Some("feature-extraction")
        || pipeline_tag == Some("sentence-similarity")
        || lower_repo.contains("embed")
        || tags_lower.iter().any(|t| t == "sentence-transformers");
    if is_embed {
        caps.push("embed".to_string());
    } else {
        caps.push("chat".to_string());
    }

    if has_mmproj
        || pipeline_tag == Some("image-text-to-text")
        || lower_repo.contains("vision")
        || lower_repo.contains("-vl")
        || lower_repo.contains("llava")
        || lower_repo.contains("gemma-3-4b")
        || lower_repo.contains("gemma-3-12b")
        || lower_repo.contains("gemma-3-27b")
    {
        caps.push("vision".to_string());
    }

    if lower_repo.contains("deepseek-r1")
        || lower_repo.contains("r1-distill")
        || lower_repo.contains("qwq")
        || lower_repo.contains("qwen3")
        || lower_repo.contains("thinking")
        || lower_repo.contains("reasoning")
    {
        caps.push("reasoning".to_string());
    }

    if lower_repo.contains("qwen")
        || lower_repo.contains("llama-3")
        || lower_repo.contains("mistral")
        || lower_repo.contains("phi-4")
        || tags_lower.iter().any(|t| t.contains("tool"))
    {
        caps.push("tools".to_string());
    }

    caps
}

fn into_summary(m: HfApiSearchModel) -> HfModelSummary {
    let repo_id = m.id;
    let (author, name) = split_repo_id(&repo_id);
    let tags = m.tags.unwrap_or_default();
    let capabilities = infer_hf_capabilities(&repo_id, &tags, m.pipeline_tag.as_deref(), false);
    let gated = match m.gated {
        Some(serde_json::Value::Bool(b)) => b,
        Some(serde_json::Value::String(ref s)) => !s.eq_ignore_ascii_case("false"),
        _ => false,
    };
    HfModelSummary {
        repo_id,
        author,
        name,
        downloads: m.downloads.unwrap_or(0),
        likes: m.likes.unwrap_or(0),
        last_modified: m.last_modified,
        tags,
        pipeline_tag: m.pipeline_tag,
        gated,
        capabilities,
    }
}

// ---------------------------------------------------------------------------
// Hugging Face JSON Wire Types
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct HfApiSearchModel {
    id: String,
    downloads: Option<u64>,
    likes: Option<u64>,
    #[serde(rename = "lastModified")]
    last_modified: Option<String>,
    tags: Option<Vec<String>>,
    pipeline_tag: Option<String>,
    gated: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct HfApiModelDetail {
    downloads: Option<u64>,
    likes: Option<u64>,
    tags: Option<Vec<String>>,
    pipeline_tag: Option<String>,
    gated: Option<serde_json::Value>,
    #[serde(rename = "cardData")]
    card_data: Option<serde_json::Value>,
    siblings: Option<Vec<HfSibling>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HfSibling {
    pub rfilename: String,
    pub size: Option<u64>,
    pub lfs: Option<HfSiblingLfs>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HfSiblingLfs {
    pub oid: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

impl HfSiblingLfs {
    pub fn sha256(&self) -> Option<String> {
        self.sha256.clone().or_else(|| self.oid.clone())
    }
}
