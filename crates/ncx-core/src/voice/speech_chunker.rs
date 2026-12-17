//! Streaming Markdown-to-Speech Sanitizer & Sentence Chunker (`#![forbid(unsafe_code)]`).
//!
//! Converts live streaming LLM `ContentDelta` fragments into clean, natural, balanced spoken
//! sentences (`40..=320` chars) so NCX Neural TTS begins speaking Sentence 1 within ~1–2 seconds
//! while the rest of the reply is still streaming.

/// Stateful streaming text-to-speech sanitizer and sentence splitter.
#[derive(Debug, Default)]
pub struct SpeechChunker {
    raw_buf: String,
    in_code_fence: bool,
    announced_code_block: bool,
    in_hidden_tag: Option<&'static str>,
}

impl SpeechChunker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.raw_buf.clear();
        self.in_code_fence = false;
        self.announced_code_block = false;
        self.in_hidden_tag = None;
    }

    /// Pushes a streaming assistant text delta and returns zero or more ready-to-speak sentences.
    pub fn push_delta(&mut self, delta: &str) -> Vec<String> {
        if delta.is_empty() {
            return Vec::new();
        }
        self.raw_buf.push_str(delta);
        self.extract_ready_sentences(false)
    }

    /// Flushes any remaining buffered spoken text when the assistant turn finishes.
    pub fn flush(&mut self) -> Vec<String> {
        let out = self.extract_ready_sentences(true);
        self.reset();
        out
    }

    /// Sanitizes an entire completed message into ordered speakable chunks (for on-demand `Speak`).
    pub fn chunk_full_text(text: &str) -> Vec<String> {
        let mut c = Self::new();
        let mut out = c.push_delta(text);
        out.extend(c.flush());
        out
    }

    fn extract_ready_sentences(&mut self, flush_all: bool) -> Vec<String> {
        // Strip hidden XML tool blocks (`<ncx_call>`, `<tool_call>`, `<tool_output>`) cleanly.
        self.strip_hidden_blocks();
        if !flush_all && self.in_hidden_tag.is_some() {
            return Vec::new();
        }

        // Process fenced code blocks line-by-line without speaking raw code punctuation aloud.
        let mut speakable_lines = Vec::new();
        if flush_all {
            let drained = std::mem::take(&mut self.raw_buf);
            for line in drained.lines() {
                self.consume_line(line, &mut speakable_lines);
            }
            let joined = speakable_lines.join(" ");
            return split_sentences(&joined, true);
        }

        // Keep the trailing incomplete line in `raw_buf` unless we have a strong sentence boundary.
        let mut ready = Vec::new();
        while let Some(nl_pos) = self.raw_buf.find('\n') {
            let line = self.raw_buf[..nl_pos].to_owned();
            self.raw_buf.drain(..=nl_pos);
            self.consume_line(&line, &mut speakable_lines);
        }

        if !speakable_lines.is_empty() {
            let joined = speakable_lines.join(" ");
            ready.extend(split_sentences(&joined, true));
        }

        // Also flush mid-line if a complete sentence (`>= 48` chars ending in `. ` / `! ` / `? `)
        // already arrived on the current line (keeps first-word TTS latency minimal!).
        if !self.in_code_fence
            && self.in_hidden_tag.is_none()
            && !self.raw_buf.contains("```")
            && !self.raw_buf.contains('<')
            && self.raw_buf.len() >= 48
            && let Some(cut) = find_sentence_boundary(&self.raw_buf)
        {
            let head = self.raw_buf[..cut].to_owned();
            self.raw_buf.drain(..cut);
            let cleaned = sanitize_markdown_for_speech(&head);
            if !cleaned.is_empty() {
                ready.push(cleaned);
            }
        }

        ready
    }

    fn strip_hidden_blocks(&mut self) {
        const TAGS: &[(&str, &str)] = &[
            ("<ncx_call>", "</ncx_call>"),
            ("<tool_call>", "</tool_call>"),
            ("<tool_output", "</tool_output>"),
        ];

        loop {
            if let Some(close_tag) = self.in_hidden_tag {
                if let Some(end) = self.raw_buf.find(close_tag) {
                    self.raw_buf.drain(..end + close_tag.len());
                    self.in_hidden_tag = None;
                } else {
                    // Still inside hidden tag; discard inner text while retaining tail in case close tag splits.
                    let keep = close_tag.len();
                    if self.raw_buf.len() > keep {
                        let drop_len = self.raw_buf.len() - keep;
                        self.raw_buf.drain(..drop_len);
                    }
                    break;
                }
            } else {
                let mut earliest: Option<(usize, &str, &'static str)> = None;
                for &(open, close) in TAGS {
                    if let Some(pos) = self.raw_buf.find(open)
                        && earliest.is_none_or(|(e_pos, _, _)| pos < e_pos)
                    {
                        earliest = Some((pos, open, close));
                    }
                }
                if let Some((pos, open, close)) = earliest {
                    if let Some(end_rel) = self.raw_buf[pos + open.len()..].find(close) {
                        let end = pos + open.len() + end_rel + close.len();
                        self.raw_buf.replace_range(pos..end, " ");
                    } else {
                        self.raw_buf.truncate(pos);
                        self.in_hidden_tag = Some(close);
                        break;
                    }
                } else {
                    break;
                }
            }
        }
    }

    fn consume_line(&mut self, line: &str, out: &mut Vec<String>) {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            self.in_code_fence = !self.in_code_fence;
            if self.in_code_fence {
                self.announced_code_block = false;
            } else if !self.announced_code_block {
                out.push("I've placed the code block on screen.".to_owned());
                self.announced_code_block = true;
            }
            return;
        }
        if self.in_code_fence {
            return;
        }
        // Skip Markdown table separator rows (`|---|---|`)
        if trimmed.starts_with('|')
            && trimmed
                .chars()
                .all(|c| c == '|' || c == '-' || c == ':' || c.is_whitespace())
        {
            return;
        }
        let cleaned = sanitize_markdown_for_speech(trimmed);
        if !cleaned.is_empty() {
            out.push(cleaned);
        }
    }
}

/// Cleans Markdown syntax, links, bullets, and raw URLs into crisp natural speech text.
pub fn sanitize_markdown_for_speech(raw: &str) -> String {
    let mut s = raw.trim().to_owned();
    if s.is_empty() {
        return String::new();
    }

    // Strip leading heading markers (`### `) or list bullets (`- `, `* `, `• `).
    while s.starts_with('#') {
        s.remove(0);
    }
    let s_trim = s.trim_start();
    let s = s_trim
        .strip_prefix("- ")
        .or_else(|| s_trim.strip_prefix("* "))
        .or_else(|| s_trim.strip_prefix("• "))
        .or_else(|| s_trim.strip_prefix("> "))
        .unwrap_or(s_trim);

    // Convert Markdown links `[label](url)` -> `label`.
    let mut no_links = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(lb) = rest.find('[') {
        no_links.push_str(&rest[..lb]);
        let after_lb = &rest[lb + 1..];
        if let Some(rb) = after_lb.find("](") {
            let label = &after_lb[..rb];
            let after_mid = &after_lb[rb + 2..];
            if let Some(rp) = after_mid.find(')') {
                no_links.push_str(label);
                rest = &after_mid[rp + 1..];
                continue;
            }
        }
        no_links.push('[');
        rest = after_lb;
    }
    no_links.push_str(rest);

    // Replace raw `https://...` / `http://...` URLs with just their host domain.
    let mut words = Vec::new();
    for tok in no_links.split_whitespace() {
        let stripped = tok
            .trim_matches(|c: char| c == '*' || c == '_' || c == '`' || c == '~')
            .replace('|', ", ");
        if stripped.starts_with("http://") || stripped.starts_with("https://") {
            let host = url::Url::parse(&stripped)
                .ok()
                .and_then(|u| u.host_str().map(ToOwned::to_owned))
                .unwrap_or_else(|| "the link".to_owned());
            words.push(host);
        } else {
            let clean_tok = stripped.replace(['`', '*', '~'], "");
            if !clean_tok.trim().is_empty() {
                words.push(clean_tok);
            }
        }
    }

    words
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn find_sentence_boundary(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for i in 32..bytes.len().saturating_sub(1) {
        if matches!(bytes[i], b'.' | b'!' | b'?') && bytes[i + 1].is_ascii_whitespace() {
            // Avoid splitting decimals like `4.7K` or `$0.05`
            let prev_digit = i > 0 && bytes[i - 1].is_ascii_digit();
            let next_digit = i + 2 < bytes.len() && bytes[i + 2].is_ascii_digit();
            if !(bytes[i] == b'.' && prev_digit && next_digit) {
                return Some(i + 2);
            }
        }
    }
    if text.len() >= 280
        && let Some(sp) = text[..280].rfind(' ')
    {
        return Some(sp + 1);
    }
    None
}

fn split_sentences(text: &str, flush_remainder: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
        let ends_sent = word.ends_with('.') || word.ends_with('!') || word.ends_with('?');
        if (ends_sent && cur.len() >= 36) || cur.len() >= 280 {
            out.push(std::mem::take(&mut cur));
        }
    }
    if flush_remainder && !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markdown_code_blocks_urls_and_chunks_sentences_for_pipelined_tts() {
        let mut chunker = SpeechChunker::new();
        let mut chunks = Vec::new();
        chunks.extend(chunker.push_delta(
            "### Fleet Health Summary\nYour Supermicro rig is running smoothly at **44 degrees** and 324 watts. ",
        ));
        chunks.extend(chunker.push_delta(
            "Check [NCX Docs](https://ncx.one/api-docs) or https://api.ncx.one/v1/models for details.\n",
        ));
        chunks.extend(chunker.push_delta(
            "<ncx_call>{\"name\":\"ncx_get_bmc_telemetry\",\"arguments\":{}}</ncx_call>\n",
        ));
        chunks.extend(chunker.push_delta("```rust\nfn main() { println!(\"hi\"); }\n```\n"));
        chunks.extend(chunker.flush());

        let joined = chunks.join(" ");
        assert!(!chunks.is_empty());
        assert!(joined.contains("44 degrees"));
        assert!(joined.contains("NCX Docs"));
        assert!(joined.contains("api.ncx.one"));
        assert!(joined.contains("placed the code block on screen"));
        assert!(!joined.contains("println!"));
        assert!(!joined.contains("ncx_call"));
        assert!(!joined.contains("**"));
        assert!(!joined.contains("###"));
    }
}
