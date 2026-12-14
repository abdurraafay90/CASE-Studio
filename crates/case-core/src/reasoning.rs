use crate::types::ReasoningChunk;

const OPEN_TAG: &str = "<think>";
const CLOSE_TAG: &str = "</think>";

/// Incremental streaming parser that separates thinking tokens from answer tokens across:
/// 1. Native `delta.reasoning_content` emitted by `llama-server`, and
/// 2. Inline `<think>...</think>` blocks split arbitrarily across SSE chunks.
#[derive(Debug, Default, Clone)]
pub struct ReasoningParser {
    in_thinking: bool,
    pending: String,
    trim_leading_after_close: bool,
}

impl ReasoningParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_thinking(&self) -> bool {
        self.in_thinking
    }

    /// Feed an incremental SSE delta. Either or both `content_delta` and `reasoning_delta`
    /// may be present in a single chunk.
    pub fn feed(
        &mut self,
        content_delta: Option<&str>,
        reasoning_delta: Option<&str>,
    ) -> ReasoningChunk {
        let mut out = ReasoningChunk::default();

        if let Some(r) = reasoning_delta {
            if !r.is_empty() {
                out.reasoning.push_str(r);
            }
        }

        if let Some(c) = content_delta {
            if !c.is_empty() {
                self.pending.push_str(c);
                self.drain(&mut out);
            }
        }

        out
    }

    /// Flush any buffered partial-tag bytes at the end of a stream.
    pub fn finish(&mut self) -> ReasoningChunk {
        let mut out = ReasoningChunk::default();
        if !self.pending.is_empty() {
            if self.in_thinking {
                out.reasoning.push_str(&self.pending);
            } else {
                out.content.push_str(&self.pending);
            }
            self.pending.clear();
        }
        out
    }

    fn drain(&mut self, out: &mut ReasoningChunk) {
        loop {
            if self.pending.is_empty() {
                break;
            }

            if !self.in_thinking {
                if self.trim_leading_after_close {
                    let trimmed = self.pending.trim_start_matches(['\r', '\n']);
                    if trimmed.len() != self.pending.len() {
                        self.pending = trimmed.to_string();
                        if self.pending.is_empty() {
                            break;
                        }
                    }
                    self.trim_leading_after_close = false;
                }

                if let Some(idx) = self.pending.find(OPEN_TAG) {
                    if idx > 0 {
                        out.content.push_str(&self.pending[..idx]);
                    }
                    self.pending.drain(..idx + OPEN_TAG.len());
                    self.in_thinking = true;
                    continue;
                }

                let keep = longest_suffix_prefix(&self.pending, OPEN_TAG);
                let emit_len = self.pending.len() - keep;
                if emit_len > 0 {
                    out.content.push_str(&self.pending[..emit_len]);
                    self.pending.drain(..emit_len);
                }
                break;
            } else {
                if let Some(idx) = self.pending.find(CLOSE_TAG) {
                    if idx > 0 {
                        out.reasoning.push_str(&self.pending[..idx]);
                    }
                    self.pending.drain(..idx + CLOSE_TAG.len());
                    self.in_thinking = false;
                    self.trim_leading_after_close = true;
                    continue;
                }

                let keep = longest_suffix_prefix(&self.pending, CLOSE_TAG);
                let emit_len = self.pending.len() - keep;
                if emit_len > 0 {
                    out.reasoning.push_str(&self.pending[..emit_len]);
                    self.pending.drain(..emit_len);
                }
                break;
            }
        }
    }
}

/// Returns the length (in bytes) of the longest non-empty suffix of `haystack`
/// that is a strict prefix of `needle`.
fn longest_suffix_prefix(haystack: &str, needle: &str) -> usize {
    let max_len = haystack.len().min(needle.len().saturating_sub(1));
    let h_bytes = haystack.as_bytes();
    let n_bytes = needle.as_bytes();
    for len in (1..=max_len).rev() {
        if h_bytes[h_bytes.len() - len..] == n_bytes[..len] {
            return len;
        }
    }
    0
}
