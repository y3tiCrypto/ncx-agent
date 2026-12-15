use egui::{Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, Ui, text::LayoutJob};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

use crate::icons::{Icon, paint_icon};
use crate::theme::ThemePalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdSegment<'a> {
    Prose(&'a str),
    CodeBlock { lang: &'a str, code: &'a str },
}

/// Splits Markdown into alternating prose sections and fenced code blocks (triple backticks)
/// so fenced blocks receive zero-CVE syntax highlighting + one-click Copy headers.
pub fn split_markdown_blocks(input: &str) -> Vec<MdSegment<'_>> {
    let mut out = Vec::new();
    let mut prose_start = 0usize;
    let mut idx = 0usize;
    let bytes = input.as_bytes();

    while idx < bytes.len() {
        let line_start = idx;
        let line_end = input[idx..]
            .find('\n')
            .map(|o| idx + o)
            .unwrap_or(bytes.len());
        let line = input[line_start..line_end].trim_end_matches('\r');
        let trimmed = line.trim_start();

        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.split_whitespace().next().unwrap_or("");
            if line_start > prose_start {
                let prose = &input[prose_start..line_start];
                if !prose.trim().is_empty() {
                    out.push(MdSegment::Prose(prose));
                }
            }
            let code_start = (line_end + 1).min(bytes.len());
            let mut cursor = code_start;
            let mut close_line_start = bytes.len();
            let mut after_close = bytes.len();

            while cursor < bytes.len() {
                let next_nl = input[cursor..]
                    .find('\n')
                    .map(|o| cursor + o)
                    .unwrap_or(bytes.len());
                let cur_line = input[cursor..next_nl].trim_end_matches('\r');
                if cur_line.trim_start().starts_with("```") {
                    close_line_start = cursor;
                    after_close = (next_nl + 1).min(bytes.len());
                    break;
                }
                cursor = (next_nl + 1).min(bytes.len());
            }

            let code = input[code_start..close_line_start].trim_end_matches(['\r', '\n']);
            out.push(MdSegment::CodeBlock { lang, code });
            idx = after_close;
            prose_start = after_close;
        } else {
            idx = (line_end + 1).min(bytes.len());
        }
    }

    if prose_start < bytes.len() {
        let tail = &input[prose_start..];
        if !tail.trim().is_empty() {
            out.push(MdSegment::Prose(tail));
        }
    }

    out
}

/// Renders assistant Markdown with native CommonMark prose and syntax-highlighted, copyable code cards.
pub fn render_rich_markdown(
    ui: &mut Ui,
    cache: &mut CommonMarkCache,
    p: &ThemePalette,
    turn_widget_id: impl std::hash::Hash + Copy + std::fmt::Debug,
    content: &str,
    copied_id: Option<&str>,
    on_copy: &mut Option<(String, String)>,
) {
    let segments = split_markdown_blocks(content);
    if segments.is_empty() {
        ui.push_id(("md_fallback", turn_widget_id), |ui| {
            CommonMarkViewer::new().show(ui, cache, content);
        });
        return;
    }

    for (seg_idx, seg) in segments.into_iter().enumerate() {
        match seg {
            MdSegment::Prose(prose) => {
                ui.push_id(("md_p", turn_widget_id, seg_idx), |ui| {
                    CommonMarkViewer::new().show(ui, cache, prose);
                });
            }
            MdSegment::CodeBlock { lang, code } => {
                ui.add_space(6.0);
                let block_key = format!("code_{seg_idx}");
                let is_copied = copied_id == Some(block_key.as_str());

                Frame::NONE
                    .fill(p.bg_code)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(0))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 2.0).max(180.0));

                        // Crisp code header bar: language badge left, Copy button right
                        Frame::NONE
                            .fill(p.bg_surface)
                            .corner_radius(CornerRadius {
                                nw: 10,
                                ne: 10,
                                sw: 0,
                                se: 0,
                            })
                            .inner_margin(Margin::symmetric(12, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let label = if lang.is_empty() { "code" } else { lang };
                                    ui.label(
                                        RichText::new(label)
                                            .monospace()
                                            .size(11.5)
                                            .color(p.text_muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let copy_label =
                                                if is_copied { "Copied" } else { "Copy" };
                                            let copy_col = if is_copied {
                                                p.success
                                            } else {
                                                p.text_secondary
                                            };
                                            let btn = Frame::NONE
                                                .fill(p.bg_elevated)
                                                .stroke(Stroke::new(1.0, p.border_subtle))
                                                .corner_radius(CornerRadius::same(6))
                                                .inner_margin(Margin::symmetric(7, 2))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                        ui.label(
                                                            RichText::new(copy_label)
                                                                .size(11.0)
                                                                .color(copy_col),
                                                        );
                                                        paint_icon(
                                                            ui,
                                                            if is_copied {
                                                                Icon::Check
                                                            } else {
                                                                Icon::Copy
                                                            },
                                                            11.0,
                                                            copy_col,
                                                        );
                                                    });
                                                })
                                                .response;
                                            if ui
                                                .interact(
                                                    btn.rect,
                                                    ui.make_persistent_id((
                                                        "copy_code",
                                                        turn_widget_id,
                                                        seg_idx,
                                                    )),
                                                    egui::Sense::click(),
                                                )
                                                .on_hover_text("Copy code block")
                                                .clicked()
                                            {
                                                *on_copy = Some((block_key, code.to_owned()));
                                            }
                                        },
                                    );
                                });
                            });

                        // Syntax-highlighted scrollable code body
                        Frame::NONE
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                egui::ScrollArea::horizontal()
                                    .id_salt(("code_scroll", turn_widget_id, seg_idx))
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        let job = highlight_code_job(lang, code, p);
                                        ui.add(egui::Label::new(job).selectable(true));
                                    });
                            });
                    });
                ui.add_space(6.0);
            }
        }
    }
}

struct SyntaxPalette {
    plain: Color32,
    keyword: Color32,
    string: Color32,
    comment: Color32,
    number: Color32,
    type_name: Color32,
    macro_attr: Color32,
}

impl SyntaxPalette {
    fn from_theme(p: &ThemePalette) -> Self {
        if p.is_dark {
            Self {
                plain: Color32::from_rgb(228, 228, 234),
                keyword: Color32::from_rgb(138, 173, 255),
                string: Color32::from_rgb(134, 239, 172),
                comment: Color32::from_rgb(113, 113, 128),
                number: Color32::from_rgb(251, 191, 36),
                type_name: Color32::from_rgb(103, 232, 249),
                macro_attr: Color32::from_rgb(196, 181, 253),
            }
        } else {
            Self {
                plain: Color32::from_rgb(24, 24, 27),
                keyword: Color32::from_rgb(29, 78, 216),
                string: Color32::from_rgb(21, 128, 61),
                comment: Color32::from_rgb(113, 113, 122),
                number: Color32::from_rgb(180, 83, 9),
                type_name: Color32::from_rgb(14, 116, 144),
                macro_attr: Color32::from_rgb(109, 40, 217),
            }
        }
    }
}

/// Zero-dependency, zero-CVE syntax highlighter returning an `egui::text::LayoutJob`.
pub fn highlight_code_job(lang: &str, code: &str, p: &ThemePalette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = FontId::monospace(12.2);
    let sp = SyntaxPalette::from_theme(p);
    let lang_l = lang.to_ascii_lowercase();

    let push = |job: &mut LayoutJob, text: &str, color: Color32, bg: Option<Color32>| {
        let mut fmt = egui::TextFormat {
            font_id: font.clone(),
            color,
            ..Default::default()
        };
        if let Some(b) = bg {
            fmt.background = b;
        }
        job.append(text, 0.0, fmt);
    };

    if matches!(lang_l.as_str(), "diff" | "patch") {
        for (idx, line) in code.lines().enumerate() {
            if idx > 0 {
                push(&mut job, "\n", sp.plain, None);
            }
            if line.starts_with('+') && !line.starts_with("+++") {
                push(&mut job, line, p.diff_add_fg, Some(p.diff_add_bg));
            } else if line.starts_with('-') && !line.starts_with("---") {
                push(&mut job, line, p.diff_del_fg, Some(p.diff_del_bg));
            } else if line.starts_with("@@") {
                push(&mut job, line, p.accent, None);
            } else {
                push(&mut job, line, sp.plain, None);
            }
        }
        return job;
    }

    let hash_comments = matches!(
        lang_l.as_str(),
        "py" | "python"
            | "sh"
            | "bash"
            | "zsh"
            | "shell"
            | "ps1"
            | "powershell"
            | "pwsh"
            | "toml"
            | "yaml"
            | "yml"
    );
    let dash_comments = matches!(lang_l.as_str(), "sql");
    let keywords = keywords_for_lang(&lang_l);

    for (line_idx, line) in code.lines().enumerate() {
        if line_idx > 0 {
            push(&mut job, "\n", sp.plain, None);
        }
        let bytes = line.as_bytes();
        let mut i = 0usize;

        while i < bytes.len() {
            let b = bytes[i];

            // Line comments (`//`, `#`, `--`)
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                push(&mut job, &line[i..], sp.comment, None);
                break;
            }
            if hash_comments && b == b'#' {
                push(&mut job, &line[i..], sp.comment, None);
                break;
            }
            if dash_comments && b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
                push(&mut job, &line[i..], sp.comment, None);
                break;
            }

            // Attributes / preprocessor (`#[...]`, `@decorator`)
            if !hash_comments && b == b'#' && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                let end = line[i..]
                    .find(']')
                    .map(|o| i + o + 1)
                    .unwrap_or(bytes.len());
                push(&mut job, &line[i..end], sp.macro_attr, None);
                i = end;
                continue;
            }

            // String literals (`"`, `'`, `` ` ``)
            if b == b'"' || b == b'\'' || b == b'`' {
                // Skip Rust lifetime tokens like `'a` or `'static`
                if b == b'\''
                    && matches!(lang_l.as_str(), "rs" | "rust")
                    && i + 1 < bytes.len()
                    && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
                {
                    let mut end = i + 2;
                    while end < bytes.len()
                        && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                    {
                        end += 1;
                    }
                    if end >= bytes.len() || bytes[end] != b'\'' {
                        push(&mut job, &line[i..end], sp.macro_attr, None);
                        i = end;
                        continue;
                    }
                }
                let quote = b;
                let mut end = i + 1;
                let mut escaped = false;
                while end < bytes.len() {
                    let cur = bytes[end];
                    if escaped {
                        escaped = false;
                    } else if cur == b'\\' {
                        escaped = true;
                    } else if cur == quote {
                        end += 1;
                        break;
                    }
                    end += 1;
                }
                push(&mut job, &line[i..end], sp.string, None);
                i = end;
                continue;
            }

            // Numeric literals
            if b.is_ascii_digit() {
                let mut end = i + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || bytes[end] == b'_'
                        || bytes[end] == b'.')
                {
                    end += 1;
                }
                push(&mut job, &line[i..end], sp.number, None);
                i = end;
                continue;
            }

            // Identifiers, keywords, types, and macros
            if b.is_ascii_alphabetic() || b == b'_' {
                let mut end = i + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                let word = &line[i..end];
                let is_macro = end < bytes.len() && bytes[end] == b'!';
                if is_macro && matches!(lang_l.as_str(), "rs" | "rust") {
                    push(&mut job, &line[i..=end], sp.macro_attr, None);
                    i = end + 1;
                    continue;
                }
                let color = if keywords.contains(&word) {
                    sp.keyword
                } else if word.as_bytes()[0].is_ascii_uppercase()
                    && word.len() > 1
                    && word.bytes().any(|c| c.is_ascii_lowercase())
                {
                    sp.type_name
                } else {
                    sp.plain
                };
                push(&mut job, word, color, None);
                i = end;
                continue;
            }

            // Advance one full UTF-8 character for punctuation/whitespace
            let ch_len = line[i..].chars().next().map(char::len_utf8).unwrap_or(1);
            push(&mut job, &line[i..i + ch_len], sp.plain, None);
            i += ch_len;
        }
    }

    job
}

fn keywords_for_lang(lang: &str) -> &'static [&'static str] {
    match lang {
        "rs" | "rust" => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
            "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
            "trait", "true", "type", "unsafe", "use", "where", "while",
        ],
        "py" | "python" => &[
            "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
            "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
            "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise",
            "return", "try", "while", "with", "yield",
        ],
        "js" | "jsx" | "ts" | "tsx" | "javascript" | "typescript" => &[
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "default",
            "delete",
            "do",
            "else",
            "enum",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "from",
            "function",
            "if",
            "implements",
            "import",
            "in",
            "instanceof",
            "interface",
            "let",
            "new",
            "null",
            "of",
            "private",
            "protected",
            "public",
            "readonly",
            "return",
            "static",
            "super",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "type",
            "typeof",
            "undefined",
            "var",
            "void",
            "while",
        ],
        "sh" | "bash" | "zsh" | "shell" | "ps1" | "powershell" | "pwsh" => &[
            "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "case", "esac",
            "function", "return", "export", "local", "exit", "true", "false", "param", "try",
            "catch", "finally", "foreach",
        ],
        "sql" => &[
            "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "CREATE", "TABLE", "INDEX", "JOIN", "LEFT", "RIGHT", "INNER", "ON", "GROUP", "BY",
            "ORDER", "LIMIT", "AND", "OR", "NOT", "NULL", "AS", "select", "from", "where",
            "insert", "update", "delete", "create", "table", "join", "on", "order", "by", "limit",
        ],
        "json" | "toml" | "yaml" | "yml" => &["true", "false", "null"],
        _ => &[
            "fn", "def", "function", "class", "struct", "enum", "let", "const", "var", "if",
            "else", "for", "while", "return", "import", "from", "pub", "async", "await", "true",
            "false", "null",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_markdown_into_prose_and_fenced_code() {
        let md = "Intro text\n\n```rust\nfn main() {}\n```\n\nOutro text";
        let segs = split_markdown_blocks(md);
        assert_eq!(segs.len(), 3);
        assert!(matches!(segs[0], MdSegment::Prose(_)));
        assert_eq!(
            segs[1],
            MdSegment::CodeBlock {
                lang: "rust",
                code: "fn main() {}"
            }
        );
        assert!(matches!(segs[2], MdSegment::Prose(_)));
    }
}
