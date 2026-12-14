use crate::db::Database;
use crate::types::{CaseError, ModelParameters, ParsedModelfile, ResolvedModel, Result};

/// Parse an Ollama-compatible `Modelfile` supporting `FROM`, `SYSTEM`, `TEMPLATE`,
/// `PARAMETER`, and `LICENSE` (including triple-quoted `"""..."""` multiline blocks).
pub fn parse_modelfile(input: &str) -> Result<ParsedModelfile> {
    let input = input.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = input.lines().collect();
    let mut idx = 0usize;

    let mut from: Option<String> = None;
    let mut system: Option<String> = None;
    let mut template: Option<String> = None;
    let mut license: Option<String> = None;
    let mut parameters = ModelParameters::default();

    while idx < lines.len() {
        let line_no = idx + 1;
        let trimmed = lines[idx].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            idx += 1;
            continue;
        }

        let (directive_raw, rest) = split_first_token(trimmed);
        let directive = directive_raw.to_ascii_uppercase();
        let rest_trimmed = rest.trim();

        match directive.as_str() {
            "FROM" => {
                if rest_trimmed.is_empty() {
                    return Err(CaseError::Modelfile(format!(
                        "line {line_no}: FROM requires a model name"
                    )));
                }
                from = Some(unquote_single(rest_trimmed));
                idx += 1;
            }
            "SYSTEM" => {
                let (val, next_idx) = parse_text_block(&lines, idx, rest_trimmed)?;
                system = Some(val);
                idx = next_idx;
            }
            "TEMPLATE" => {
                let (val, next_idx) = parse_text_block(&lines, idx, rest_trimmed)?;
                template = Some(val);
                idx = next_idx;
            }
            "LICENSE" => {
                let (val, next_idx) = parse_text_block(&lines, idx, rest_trimmed)?;
                license = Some(val);
                idx = next_idx;
            }
            "PARAMETER" => {
                let (param_key, param_val_raw) = split_first_token(rest_trimmed);
                let param_val = param_val_raw.trim();
                if param_key.is_empty() || param_val.is_empty() {
                    return Err(CaseError::Modelfile(format!(
                        "line {line_no}: PARAMETER requires '<name> <value>'"
                    )));
                }
                apply_parameter(&mut parameters, param_key, param_val, line_no)?;
                idx += 1;
            }
            "ADAPTER" | "MESSAGE" => {
                // Recognized Ollama directives ignored gracefully in v1
                idx += 1;
            }
            other => {
                return Err(CaseError::Modelfile(format!(
                    "line {line_no}: unknown directive '{other}'"
                )));
            }
        }
    }

    let from = from.ok_or_else(|| {
        CaseError::Modelfile("Modelfile is missing required FROM directive".into())
    })?;

    Ok(ParsedModelfile {
        from,
        system,
        template,
        parameters,
        license,
        raw: input.to_string(),
    })
}

/// Render a preset's configuration back into an Ollama-compatible `Modelfile` string.
pub fn render_modelfile(
    base_model_id: &str,
    system_prompt: Option<&str>,
    template: Option<&str>,
    params: &ModelParameters,
) -> String {
    let mut out = format!("FROM {base_model_id}\n");
    if let Some(sys) = system_prompt {
        if !sys.is_empty() {
            if sys.contains('\n') {
                out.push_str(&format!("SYSTEM \"\"\"\n{sys}\n\"\"\"\n"));
            } else {
                out.push_str(&format!("SYSTEM \"{}\"\n", escape_quotes(sys)));
            }
        }
    }
    if let Some(tmpl) = template {
        if !tmpl.is_empty() {
            out.push_str(&format!("TEMPLATE \"\"\"\n{tmpl}\n\"\"\"\n"));
        }
    }
    if let Some(v) = params.temperature {
        out.push_str(&format!("PARAMETER temperature {v}\n"));
    }
    if let Some(v) = params.top_p {
        out.push_str(&format!("PARAMETER top_p {v}\n"));
    }
    if let Some(v) = params.top_k {
        out.push_str(&format!("PARAMETER top_k {v}\n"));
    }
    if let Some(v) = params.repeat_penalty {
        out.push_str(&format!("PARAMETER repeat_penalty {v}\n"));
    }
    if let Some(v) = params.num_ctx {
        out.push_str(&format!("PARAMETER num_ctx {v}\n"));
    }
    if let Some(v) = params.num_predict {
        out.push_str(&format!("PARAMETER num_predict {v}\n"));
    }
    if let Some(v) = params.seed {
        out.push_str(&format!("PARAMETER seed {v}\n"));
    }
    if let Some(v) = params.mirostat {
        out.push_str(&format!("PARAMETER mirostat {v}\n"));
    }
    if let Some(v) = params.mirostat_tau {
        out.push_str(&format!("PARAMETER mirostat_tau {v}\n"));
    }
    if let Some(v) = params.mirostat_eta {
        out.push_str(&format!("PARAMETER mirostat_eta {v}\n"));
    }
    if let Some(v) = params.presence_penalty {
        out.push_str(&format!("PARAMETER presence_penalty {v}\n"));
    }
    if let Some(v) = params.frequency_penalty {
        out.push_str(&format!("PARAMETER frequency_penalty {v}\n"));
    }
    for s in &params.stop {
        out.push_str(&format!("PARAMETER stop \"{}\"\n", escape_quotes(s)));
    }
    out
}

/// Resolve a model or preset ID against SQLite, returning the base model and merged parameters.
pub fn resolve_model(db: &Database, id: &str, default_ctx_size: u32) -> Result<ResolvedModel> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err(CaseError::InvalidInput("model id cannot be empty".into()));
    }

    // 1. Exact or `:latest` preset lookup
    let preset = db
        .get_preset(trimmed)?
        .or_else(|| {
            if !trimmed.contains(':') {
                db.get_preset(&format!("{trimmed}:latest")).ok().flatten()
            } else {
                None
            }
        });

    if let Some(p) = preset {
        let base_model = db.get_model(&p.base_model_id)?.ok_or_else(|| {
            CaseError::NotFound(format!(
                "base model '{}' for preset '{}' not found",
                p.base_model_id, p.id
            ))
        })?;
        let effective_ctx_size = compute_effective_ctx(
            p.parameters.num_ctx,
            default_ctx_size,
            base_model.context_length,
        );
        return Ok(ResolvedModel {
            requested_id: trimmed.to_string(),
            base_model,
            system_prompt: p.system_prompt.clone(),
            template: p.template.clone(),
            parameters: p.parameters.clone(),
            preset: Some(p),
            effective_ctx_size,
        });
    }

    // 2. Exact or `:latest` base model lookup
    let model = db
        .get_model(trimmed)?
        .or_else(|| {
            if !trimmed.contains(':') {
                db.get_model(&format!("{trimmed}:latest")).ok().flatten()
            } else {
                None
            }
        })
        .ok_or_else(|| CaseError::NotFound(format!("model '{trimmed}' not found")))?;

    let effective_ctx_size = compute_effective_ctx(None, default_ctx_size, model.context_length);

    Ok(ResolvedModel {
        requested_id: trimmed.to_string(),
        base_model: model,
        preset: None,
        system_prompt: None,
        template: None,
        parameters: ModelParameters::default(),
        effective_ctx_size,
    })
}

fn compute_effective_ctx(
    requested: Option<u32>,
    default_ctx: u32,
    model_max: Option<u32>,
) -> u32 {
    let desired = requested.unwrap_or(default_ctx).max(512);
    match model_max {
        Some(max_ctx) if max_ctx > 0 => desired.min(max_ctx),
        _ => desired,
    }
}

fn split_first_token(s: &str) -> (&str, &str) {
    match s.find(char::is_whitespace) {
        Some(pos) => (&s[..pos], s[pos..].trim_start()),
        None => (s, ""),
    }
}

fn parse_text_block(lines: &[&str], start_idx: usize, rest: &str) -> Result<(String, usize)> {
    let line_no = start_idx + 1;
    if let Some(after_open) = rest.strip_prefix("\"\"\"") {
        // Single-line triple-quoted block: `SYSTEM """hello"""`
        if let Some(end_pos) = after_open.find("\"\"\"") {
            return Ok((after_open[..end_pos].to_string(), start_idx + 1));
        }

        let mut buf = String::new();
        if !after_open.is_empty() {
            buf.push_str(after_open);
            buf.push('\n');
        }
        let mut i = start_idx + 1;
        while i < lines.len() {
            if let Some(end_pos) = lines[i].find("\"\"\"") {
                buf.push_str(&lines[i][..end_pos]);
                return Ok((buf.trim_end_matches('\n').to_string(), i + 1));
            }
            buf.push_str(lines[i]);
            buf.push('\n');
            i += 1;
        }
        return Err(CaseError::Modelfile(format!(
            "line {line_no}: unterminated triple-quoted block"
        )));
    }

    Ok((unquote_single(rest), start_idx + 1))
}

fn unquote_single(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        inner
            .replace("\\\"", "\"")
            .replace("\\n", "\n")
            .replace("\\t", "\t")
            .replace("\\\\", "\\")
    } else {
        trimmed.to_string()
    }
}

fn escape_quotes(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn apply_parameter(
    params: &mut ModelParameters,
    key: &str,
    val: &str,
    line_no: usize,
) -> Result<()> {
    let parse_f32 = |v: &str| {
        v.parse::<f32>().map_err(|_| {
            CaseError::Modelfile(format!(
                "line {line_no}: invalid float value '{v}' for parameter '{key}'"
            ))
        })
    };
    let parse_i32 = |v: &str| {
        v.parse::<i32>().map_err(|_| {
            CaseError::Modelfile(format!(
                "line {line_no}: invalid integer value '{v}' for parameter '{key}'"
            ))
        })
    };
    let parse_u32 = |v: &str| {
        v.parse::<u32>().map_err(|_| {
            CaseError::Modelfile(format!(
                "line {line_no}: invalid unsigned integer '{v}' for parameter '{key}'"
            ))
        })
    };
    let parse_i64 = |v: &str| {
        v.parse::<i64>().map_err(|_| {
            CaseError::Modelfile(format!(
                "line {line_no}: invalid integer value '{v}' for parameter '{key}'"
            ))
        })
    };

    match key.to_ascii_lowercase().as_str() {
        "temperature" => params.temperature = Some(parse_f32(val)?),
        "top_p" => params.top_p = Some(parse_f32(val)?),
        "top_k" => params.top_k = Some(parse_i32(val)?),
        "repeat_penalty" => params.repeat_penalty = Some(parse_f32(val)?),
        "num_ctx" => params.num_ctx = Some(parse_u32(val)?),
        "num_predict" => params.num_predict = Some(parse_i32(val)?),
        "seed" => params.seed = Some(parse_i64(val)?),
        "stop" => params.stop.push(unquote_single(val)),
        "mirostat" => params.mirostat = Some(parse_i32(val)?),
        "mirostat_tau" => params.mirostat_tau = Some(parse_f32(val)?),
        "mirostat_eta" => params.mirostat_eta = Some(parse_f32(val)?),
        "presence_penalty" => params.presence_penalty = Some(parse_f32(val)?),
        "frequency_penalty" => params.frequency_penalty = Some(parse_f32(val)?),
        other => {
            return Err(CaseError::Modelfile(format!(
                "line {line_no}: unsupported parameter '{other}'"
            )));
        }
    }
    Ok(())
}
