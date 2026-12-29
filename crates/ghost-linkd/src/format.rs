//! Pure Telegram output formatting and splitting for agent final answers.
//!
//! The formatter converts a conservative subset of CommonMark into the HTML
//! tags accepted by Telegram's `parse_mode=HTML` and escapes all untrusted text
//! and attributes. Only `http://` and `https://` links are kept. The splitter
//! budgets chunks in UTF-16 code units and preserves fenced code blocks by
//! closing and reopening them across chunk boundaries.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use url::Url;

/// Safe per-message UTF-16 budget used for Telegram text messages.
///
/// Telegram accepts up to 4096 characters after entity parsing; keeping the
/// source budget at 4000 leaves room for conversion and entity overhead.
pub const TELEGRAM_SAFE_MESSAGE_UTF16_UNITS: usize = 4000;

/// Answers longer than this many UTF-16 code units are sent as a document.
pub const DOCUMENT_THRESHOLD_UTF16_UNITS: usize = 12_000;

/// Returns the number of UTF-16 code units in `text`.
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Escapes untrusted text for Telegram HTML message content.
///
/// Ampersands, `<`, and `>` are replaced with HTML entities; the result is
/// safe to place inside Telegram-supported tags such as `<code>` or `<pre>`.
pub fn escape_html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_escaped_text(text, &mut out);
    out
}

/// Converts Markdown to Telegram-supported HTML with all untrusted text escaped.
pub fn markdown_to_telegram_html(markdown: &str) -> String {
    let parser = Parser::new_ext(markdown, Options::ENABLE_FOOTNOTES);
    let mut renderer = HtmlRenderer::new();
    for event in parser {
        renderer.event(event);
    }
    renderer.out
}

#[derive(Clone, Copy)]
enum ListKind {
    Unordered,
    Ordered(u64),
}

struct HtmlRenderer {
    out: String,
    code_block_close: Option<&'static str>,
    list_stack: Vec<ListKind>,
    item_paragraphs: Vec<usize>,
    blockquote_paragraphs: Vec<usize>,
    link_stack: Vec<bool>,
}

impl HtmlRenderer {
    fn new() -> Self {
        Self {
            out: String::new(),
            code_block_close: None,
            list_stack: Vec::new(),
            item_paragraphs: Vec::new(),
            blockquote_paragraphs: Vec::new(),
            link_stack: Vec::new(),
        }
    }

    fn ensure_block_separator(&mut self) {
        if self.out.is_empty() || self.out.ends_with("\n\n") {
            return;
        }
        if self.out.ends_with('\n') {
            self.out.push('\n');
        } else {
            self.out.push_str("\n\n");
        }
    }

    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => {
                if self.code_block_close.is_some() {
                    push_escaped_code(&text, &mut self.out);
                } else {
                    push_escaped_text(&text, &mut self.out);
                }
            }
            Event::Code(code) => {
                self.out.push_str("<code>");
                push_escaped_code(&code, &mut self.out);
                self.out.push_str("</code>");
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                push_escaped_text(&math, &mut self.out);
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                push_escaped_text(&html, &mut self.out);
            }
            Event::FootnoteReference(label) => {
                self.out.push_str("[^");
                push_escaped_text(&label, &mut self.out);
                self.out.push(']');
            }
            Event::SoftBreak | Event::HardBreak => self.out.push('\n'),
            Event::Rule => {
                if !self.list_stack.is_empty() || !self.blockquote_paragraphs.is_empty() {
                    if !self.out.is_empty() && !self.out.ends_with('\n') {
                        self.out.push('\n');
                    }
                } else {
                    self.ensure_block_separator();
                }
                self.out.push_str("────────");
            }
            Event::TaskListMarker(checked) => {
                self.out.push_str(if checked { "[x] " } else { "[ ] " });
            }
        }
    }

    fn start_tag(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                if !self.list_stack.is_empty() {
                    if let Some(count) = self.item_paragraphs.last_mut() {
                        if *count > 0 {
                            self.out.push_str("\n\n");
                        }
                        *count += 1;
                    }
                } else if !self.blockquote_paragraphs.is_empty() {
                    if let Some(count) = self.blockquote_paragraphs.last_mut() {
                        if *count > 0 {
                            self.out.push_str("\n\n");
                        }
                        *count += 1;
                    }
                } else {
                    self.ensure_block_separator();
                }
            }
            Tag::Heading { .. } => {
                if self.list_stack.is_empty() && self.blockquote_paragraphs.is_empty() {
                    self.ensure_block_separator();
                } else {
                    if let Some(count) = self.blockquote_paragraphs.last_mut() {
                        if *count > 0 {
                            self.out.push('\n');
                        }
                        *count += 1;
                    } else if !self.out.is_empty() && !self.out.ends_with('\n') {
                        self.out.push('\n');
                    }
                }
                self.out.push_str("<b>");
            }
            Tag::BlockQuote(_) => {
                if self.list_stack.is_empty() && self.blockquote_paragraphs.is_empty() {
                    self.ensure_block_separator();
                } else if !self.out.is_empty()
                    && !self.out.ends_with('\n')
                    && !self.out.ends_with("<blockquote>")
                {
                    self.out.push('\n');
                }
                self.out.push_str("<blockquote>");
                self.blockquote_paragraphs.push(0);
            }
            Tag::CodeBlock(kind) => {
                if !self.list_stack.is_empty() {
                    if !self.out.is_empty() && !self.out.ends_with('\n') {
                        self.out.push('\n');
                    }
                } else if !self.blockquote_paragraphs.is_empty() {
                    if let Some(count) = self.blockquote_paragraphs.last_mut() {
                        if *count > 0 && !self.out.ends_with('\n') {
                            self.out.push('\n');
                        }
                        *count += 1;
                    }
                } else {
                    self.ensure_block_separator();
                }
                match kind {
                    CodeBlockKind::Fenced(info) => {
                        let language = sanitize_language(&info);
                        if language.is_empty() {
                            self.out.push_str("<pre>");
                            self.code_block_close = Some("</pre>");
                        } else {
                            self.out.push_str("<pre><code class=\"language-");
                            self.out.push_str(&language);
                            self.out.push_str("\">");
                            self.code_block_close = Some("</code></pre>");
                        }
                    }
                    CodeBlockKind::Indented => {
                        self.out.push_str("<pre>");
                        self.code_block_close = Some("</pre>");
                    }
                }
            }
            Tag::HtmlBlock
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Table(_)
            | Tag::TableHead
            | Tag::TableRow
            | Tag::TableCell
            | Tag::MetadataBlock(_) => {}
            Tag::List(start) => {
                if self.list_stack.is_empty() {
                    if self.blockquote_paragraphs.is_empty() {
                        self.ensure_block_separator();
                    } else {
                        if !self.out.is_empty()
                            && !self.out.ends_with('\n')
                            && !self.out.ends_with("<blockquote>")
                        {
                            self.out.push('\n');
                        }
                        if let Some(count) = self.blockquote_paragraphs.last_mut() {
                            *count += 1;
                        }
                    }
                } else if !self.out.is_empty() && !self.out.ends_with('\n') {
                    self.out.push('\n');
                }
                self.list_stack.push(match start {
                    Some(number) => ListKind::Ordered(number),
                    None => ListKind::Unordered,
                });
            }
            Tag::Item => {
                if !self.out.is_empty() && !self.out.ends_with('\n') {
                    self.out.push('\n');
                }
                let depth = self.list_stack.len().saturating_sub(1);
                for _ in 0..depth {
                    self.out.push_str("  ");
                }
                let marker = match self.list_stack.last_mut() {
                    Some(ListKind::Unordered) | None => "• ".to_owned(),
                    Some(ListKind::Ordered(next)) => {
                        let marker = format!("{next}. ");
                        *next = next.saturating_add(1);
                        marker
                    }
                };
                self.out.push_str(&marker);
                self.item_paragraphs.push(0);
            }
            Tag::Emphasis => self.out.push_str("<i>"),
            Tag::Strong => self.out.push_str("<b>"),
            Tag::Strikethrough | Tag::Superscript | Tag::Subscript => {}
            Tag::Link { dest_url, .. } => {
                if let Some(url) = safe_link_url(&dest_url) {
                    self.out.push_str("<a href=\"");
                    push_escaped_attr(&url, &mut self.out);
                    self.out.push_str("\">");
                    self.link_stack.push(true);
                } else {
                    self.link_stack.push(false);
                }
            }
            Tag::Image { .. } => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {}
            TagEnd::Heading(_) => self.out.push_str("</b>"),
            TagEnd::BlockQuote(_) => {
                self.blockquote_paragraphs.pop();
                self.out.push_str("</blockquote>");
            }
            TagEnd::CodeBlock => {
                if let Some(close) = self.code_block_close.take() {
                    self.out.push_str(close);
                }
            }
            TagEnd::List(_) => {
                self.list_stack.pop();
            }
            TagEnd::Item => {
                self.item_paragraphs.pop();
            }
            TagEnd::Emphasis => self.out.push_str("</i>"),
            TagEnd::Strong => self.out.push_str("</b>"),
            TagEnd::Link => {
                if self.link_stack.pop() == Some(true) {
                    self.out.push_str("</a>");
                }
            }
            TagEnd::HtmlBlock
            | TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Table
            | TagEnd::TableHead
            | TagEnd::TableRow
            | TagEnd::TableCell
            | TagEnd::MetadataBlock(_)
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Image => {}
        }
    }
}

fn push_escaped_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

fn push_escaped_code(text: &str, out: &mut String) {
    push_escaped_text(text, out);
}

fn push_escaped_attr(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

fn sanitize_language(info: &str) -> String {
    let token = info.split_whitespace().next().unwrap_or_default();
    token
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '.' | '#' | '-'))
        .collect()
}

fn safe_link_url(destination: &str) -> Option<String> {
    let trimmed = destination.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
        return None;
    }
    Some(trimmed.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FenceState {
    marker: char,
    len: usize,
    info: String,
}

impl FenceState {
    fn marker_run(&self) -> String {
        std::iter::repeat_n(self.marker, self.len).collect()
    }

    fn open_line(&self, newline: bool) -> String {
        let mut line = self.marker_run();
        line.push_str(&self.info);
        if newline {
            line.push('\n');
        }
        line
    }

    fn close_line(&self, newline: bool) -> String {
        let mut line = self.marker_run();
        if newline {
            line.push('\n');
        }
        line
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FenceLineKind {
    None,
    Open,
    Close,
}

#[derive(Clone, Debug)]
struct LineInfo {
    start: usize,
    end: usize,
    content_end: usize,
    has_newline: bool,
    kind: FenceLineKind,
    fence_before: Option<FenceState>,
    fence_after: Option<FenceState>,
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn truncate_utf16(text: &str, max_units: usize) -> String {
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let units = ch.len_utf16();
        if used + units > max_units {
            break;
        }
        out.push(ch);
        used += units;
    }
    out
}

fn cap_marker_len(raw_len: usize, max_units: usize) -> usize {
    let fit = max_units.saturating_sub(4) / 2;
    raw_len.min(fit.max(3))
}

fn parse_opening_fence(line: &str, max_units: usize) -> Option<FenceState> {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let marker_byte = marker as u8;
    let raw_len = rest.bytes().take_while(|byte| *byte == marker_byte).count();
    if raw_len < 3 {
        return None;
    }
    let info = &rest[raw_len..];
    if marker == '`' && info.contains('`') {
        return None;
    }
    let len = cap_marker_len(raw_len, max_units);
    let max_info_units = max_units.saturating_sub(len.saturating_mul(2).saturating_add(4));
    Some(FenceState {
        marker,
        len,
        info: truncate_utf16(info.trim(), max_info_units),
    })
}

fn is_closing_fence(line: &str, fence: &FenceState) -> bool {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let marker_byte = fence.marker as u8;
    let run = rest.bytes().take_while(|byte| *byte == marker_byte).count();
    if run < fence.len {
        return false;
    }
    rest[run..].chars().all(|ch| ch == ' ' || ch == '\t')
}

fn parse_lines(text: &str, max_units: usize) -> Vec<LineInfo> {
    let mut lines = Vec::new();
    let mut active: Option<FenceState> = None;
    let mut start = 0usize;
    for raw in text.split_inclusive('\n') {
        let end = start + raw.len();
        let has_newline = raw.ends_with('\n');
        let content_end = if has_newline { end - 1 } else { end };
        let content = &text[start..content_end];
        let (kind, fence_before, fence_after) = if let Some(fence) = active.as_ref() {
            if is_closing_fence(content, fence) {
                (FenceLineKind::Close, Some(fence.clone()), None)
            } else {
                (
                    FenceLineKind::None,
                    Some(fence.clone()),
                    Some(fence.clone()),
                )
            }
        } else if let Some(fence) = parse_opening_fence(content, max_units) {
            (FenceLineKind::Open, None, Some(fence.clone()))
        } else {
            (FenceLineKind::None, None, None)
        };
        if kind == FenceLineKind::Open {
            active = fence_after.clone();
        } else if kind == FenceLineKind::Close {
            active = None;
        }
        lines.push(LineInfo {
            start,
            end,
            content_end,
            has_newline,
            kind,
            fence_before,
            fence_after,
        });
        start = end;
    }
    lines
}

#[derive(Clone)]
struct Choice {
    next_pos: usize,
    next_line: usize,
    next_offset: usize,
    priority: u8,
    text_len: usize,
    fence_after: Option<FenceState>,
}

fn update_best(best: &mut Option<Choice>, candidate: Choice) {
    let replace = match best {
        None => true,
        Some(current) => {
            candidate.priority > current.priority
                || (candidate.priority == current.priority && candidate.next_pos > current.next_pos)
        }
    };
    if replace {
        *best = Some(candidate);
    }
}

fn candidate_total(
    prefix_units: usize,
    content_units: usize,
    fence_after: Option<&FenceState>,
    last_char: Option<char>,
) -> Option<usize> {
    let suffix = match fence_after {
        None => 0,
        Some(fence) => fence.len + usize::from(last_char != Some('\n')),
    };
    prefix_units.checked_add(content_units)?.checked_add(suffix)
}

/// Splits Markdown source into chunks of at most `max_units` UTF-16 code units.
///
/// The splitter normalizes CRLF/CR line endings to LF, prefers paragraph, line,
/// and space boundaries in that order, and only hard-splits when unavoidable.
/// It never splits a Unicode scalar value. Fenced code blocks are kept intact
/// across chunks: a chunk that ends inside a fence is closed, and the next
/// chunk reopens the same fence with its language info. Fence overhead and
/// language truncation are included in the budget.
pub fn split_for_telegram(text: &str, max_units: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let max_units = max_units.max(1);
    let normalized = normalize_newlines(text);
    let lines = parse_lines(&normalized, max_units);
    let mut chunks = Vec::new();
    let mut line_idx = 0usize;
    let mut offset = 0usize;

    while line_idx < lines.len() {
        let source_fence = lines[line_idx].fence_before.clone();
        let prefix = source_fence
            .as_ref()
            .map(|fence| fence.open_line(true))
            .unwrap_or_default();
        let prefix_units = utf16_len(&prefix);
        let mut scan_text = String::new();
        let mut content_units = 0usize;
        let mut best: Option<Choice> = None;
        let mut scan_line = line_idx;
        let mut scan_offset = offset;
        let mut current_fence = source_fence.clone();

        while scan_line < lines.len() {
            let line = &lines[scan_line];
            if scan_offset == 0 && line.kind != FenceLineKind::None {
                let emitted = match line.kind {
                    FenceLineKind::Open => line
                        .fence_after
                        .as_ref()
                        .map(|fence| fence.open_line(line.has_newline))
                        .unwrap_or_default(),
                    FenceLineKind::Close => line
                        .fence_before
                        .as_ref()
                        .map(|fence| fence.close_line(line.has_newline))
                        .unwrap_or_default(),
                    FenceLineKind::None => String::new(),
                };
                let emitted_units = utf16_len(&emitted);
                if prefix_units
                    .saturating_add(content_units)
                    .saturating_add(emitted_units)
                    > max_units
                {
                    break;
                }
                let text_before_len = scan_text.len();
                let emitted_last = emitted.chars().next_back();
                scan_text.push_str(&emitted);
                content_units += emitted_units;
                current_fence = line.fence_after.clone();
                let end_of_text = line.end >= normalized.len();
                if line.kind == FenceLineKind::Close || end_of_text || text_before_len > 0 {
                    let last_char = emitted_last.or_else(|| prefix.chars().next_back());
                    if let Some(total) = candidate_total(
                        prefix_units,
                        content_units,
                        current_fence.as_ref(),
                        last_char,
                    ) && total <= max_units
                    {
                        update_best(
                            &mut best,
                            Choice {
                                next_pos: line.end,
                                next_line: scan_line + 1,
                                next_offset: 0,
                                priority: if end_of_text { 4 } else { 2 },
                                text_len: scan_text.len(),
                                fence_after: current_fence.clone(),
                            },
                        );
                    }
                }
                scan_line += 1;
                scan_offset = 0;
            } else {
                let start_abs = line.start + scan_offset;
                if start_abs >= line.end {
                    scan_line += 1;
                    scan_offset = 0;
                    continue;
                }
                let mut consumed_any = false;
                let mut hit_budget = false;
                for (relative, ch) in normalized[start_abs..line.end].char_indices() {
                    let absolute = start_abs + relative;
                    let char_units = ch.len_utf16();
                    if prefix_units
                        .saturating_add(content_units)
                        .saturating_add(char_units)
                        > max_units
                    {
                        hit_budget = true;
                        break;
                    }
                    scan_text.push(ch);
                    content_units += char_units;
                    consumed_any = true;
                    let next_abs = absolute + ch.len_utf8();
                    let is_line_end = next_abs == line.end;
                    let fence_after = current_fence.clone();
                    if let Some(total) =
                        candidate_total(prefix_units, content_units, fence_after.as_ref(), Some(ch))
                        && total <= max_units
                    {
                        let priority = if next_abs == normalized.len() {
                            4
                        } else if is_line_end {
                            if normalized[line.start..line.content_end].trim().is_empty() {
                                3
                            } else {
                                2
                            }
                        } else if ch == ' ' || ch == '\t' {
                            1
                        } else {
                            0
                        };
                        let (next_line, next_offset) = if is_line_end {
                            (scan_line + 1, 0)
                        } else {
                            (scan_line, next_abs - line.start)
                        };
                        update_best(
                            &mut best,
                            Choice {
                                next_pos: next_abs,
                                next_line,
                                next_offset,
                                priority,
                                text_len: scan_text.len(),
                                fence_after,
                            },
                        );
                    }
                }
                if hit_budget || !consumed_any {
                    break;
                }
                scan_line += 1;
                scan_offset = 0;
            }
        }

        if let Some(choice) = best {
            let mut chunk = prefix;
            chunk.push_str(&scan_text[..choice.text_len]);
            if let Some(fence) = &choice.fence_after {
                if !chunk.ends_with('\n') {
                    chunk.push('\n');
                }
                chunk.push_str(&fence.marker_run());
            }
            chunks.push(chunk);
            if choice.fence_after.is_some()
                && choice.next_offset == 0
                && choice.next_line < lines.len()
                && lines[choice.next_line].kind == FenceLineKind::Close
            {
                // The synthetic close already ended the code block; consume
                // the source closing fence so the next chunk does not start
                // with an empty code block.
                line_idx = choice.next_line + 1;
                offset = 0;
            } else {
                line_idx = choice.next_line;
                offset = choice.next_offset;
            }
        } else {
            let (chunk, next_line, next_offset) =
                forced_progress(&normalized, &lines, line_idx, offset, source_fence.as_ref());
            chunks.push(chunk);
            line_idx = next_line;
            offset = next_offset;
        }
    }
    chunks
}

fn forced_progress(
    normalized: &str,
    lines: &[LineInfo],
    line_idx: usize,
    offset: usize,
    source_fence: Option<&FenceState>,
) -> (String, usize, usize) {
    let line = &lines[line_idx];
    let mut chunk = source_fence
        .map(|fence| fence.open_line(true))
        .unwrap_or_default();
    let (next_line, next_offset, fence_after) = if offset == 0 && line.kind != FenceLineKind::None {
        match line.kind {
            FenceLineKind::Open => {
                if let Some(fence) = &line.fence_after {
                    chunk.push_str(&fence.open_line(line.has_newline));
                }
            }
            FenceLineKind::Close => {
                if let Some(fence) = &line.fence_before {
                    chunk.push_str(&fence.close_line(line.has_newline));
                }
            }
            FenceLineKind::None => {}
        }
        (line_idx + 1, 0, line.fence_after.clone())
    } else {
        let start = line.start + offset;
        let Some(ch) = normalized[start..line.end].chars().next() else {
            return (chunk, line_idx + 1, 0);
        };
        chunk.push(ch);
        let next_abs = start + ch.len_utf8();
        if next_abs >= line.end {
            (line_idx + 1, 0, line.fence_after.clone())
        } else {
            (line_idx, next_abs - line.start, line.fence_after.clone())
        }
    };
    if let Some(fence) = &fence_after {
        if !chunk.ends_with('\n') {
            chunk.push('\n');
        }
        chunk.push_str(&fence.marker_run());
    }
    (chunk, next_line, next_offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_balanced_tags(html: &str) {
        let mut stack: Vec<String> = Vec::new();
        let mut rest = html;
        while let Some(position) = rest.find('<') {
            let text_before = &rest[..position];
            assert!(
                !text_before.contains('>'),
                "unescaped '>' in text: {html:?}"
            );
            let after_open = &rest[position + 1..];
            let end = after_open.find('>').expect("tag must close with '>'");
            let tag = &after_open[..end];
            if let Some(name) = tag.strip_prefix('/') {
                let expected = stack.pop().expect("closing tag must match open tag");
                assert_eq!(name, expected, "mismatched closing tag in {html:?}");
            } else {
                let name = tag
                    .split_whitespace()
                    .next()
                    .expect("tag must have a name")
                    .to_owned();
                assert!(
                    matches!(
                        name.as_str(),
                        "b" | "i" | "code" | "pre" | "a" | "blockquote"
                    ),
                    "unsupported HTML tag <{name}> in {html:?}"
                );
                stack.push(name);
            }
            rest = &after_open[end + 1..];
        }
        assert!(
            !rest.contains('<') && !rest.contains('>'),
            "unescaped angle bracket in text: {html:?}"
        );
        assert!(stack.is_empty(), "unclosed tags {stack:?} in {html:?}");
    }

    fn assert_balanced_code_fences(chunk: &str) {
        let normalized = normalize_newlines(chunk);
        let lines = parse_lines(&normalized, 100_000);
        let still_open = lines
            .last()
            .and_then(|line| line.fence_after.as_ref())
            .is_some();
        assert!(!still_open, "chunk ends inside a code fence: {chunk:?}");
    }

    fn assert_chunks_within(chunks: &[String], max_units: usize) {
        for chunk in chunks {
            assert!(
                utf16_len(chunk) <= max_units,
                "chunk is {} units (max {max_units}): {chunk:?}",
                utf16_len(chunk)
            );
        }
    }

    #[test]
    fn escape_html_text_escapes_untrusted_content() {
        assert_eq!(
            escape_html_text("a & <b> > \"q\" 's'"),
            "a &amp; &lt;b&gt; &gt; \"q\" 's'"
        );
        assert_eq!(escape_html_text(""), "");
    }

    #[test]
    fn escapes_raw_html_text_quotes_and_entities() {
        assert_eq!(
            markdown_to_telegram_html("<script>alert(1)</script>"),
            "&lt;script&gt;alert(1)&lt;/script&gt;"
        );
        assert_eq!(
            markdown_to_telegram_html("a & b < c > d \"quoted\""),
            "a &amp; b &lt; c &gt; d \"quoted\""
        );
        assert_eq!(
            markdown_to_telegram_html("raw <b>bold</b> here"),
            "raw &lt;b&gt;bold&lt;/b&gt; here"
        );
        assert_eq!(
            markdown_to_telegram_html("<div>\nsneaky & stuff\n</div>"),
            "&lt;div&gt;\nsneaky &amp; stuff\n&lt;/div&gt;"
        );
        assert_balanced_tags(&markdown_to_telegram_html(
            "<script>alert(1)</script> a & b < c > d",
        ));
    }

    #[test]
    fn formats_inline_emphasis_code_and_safe_links() {
        assert_eq!(
            markdown_to_telegram_html("**bold** and *italic* and `a < b & c`"),
            "<b>bold</b> and <i>italic</i> and <code>a &lt; b &amp; c</code>"
        );
        let html = markdown_to_telegram_html(
            "[site](https://example.com/path?a=1&b=2) and [plain](http://example.com)",
        );
        assert_eq!(
            html,
            "<a href=\"https://example.com/path?a=1&amp;b=2\">site</a> and <a href=\"http://example.com\">plain</a>"
        );
        assert_balanced_tags(&html);
    }

    #[test]
    fn rejects_unsafe_links_and_escapes_attributes() {
        for markdown in [
            "[x](javascript:alert(1))",
            "[x](data:text/html,hi)",
            "[x](tg://resolve?domain=x)",
            "[x](mailto:a@example.com)",
            "[x](/relative/path)",
            "[x](https://exa mple.com)",
        ] {
            let html = markdown_to_telegram_html(markdown);
            assert!(!html.contains("<a "), "unsafe link kept as tag: {html}");
            assert!(!html.contains("javascript:"), "{html}");
            assert!(!html.contains("data:"), "{html}");
            assert!(!html.contains("tg:"), "{html}");
            assert!(html.contains('x'), "{html}");
            assert_balanced_tags(&html);
        }

        let injection = markdown_to_telegram_html("[x](https://example.com/\"onmouseover=\"evil)");
        assert!(!injection.contains("\" onmouseover=\""), "{injection}");
        assert!(!injection.contains(" onmouseover=\""), "{injection}");
        assert_balanced_tags(&injection);

        let escaped = markdown_to_telegram_html("[x](https://example.com/a?x=1&y=2)");
        assert!(
            escaped.contains("href=\"https://example.com/a?x=1&amp;y=2\""),
            "{escaped}"
        );
        assert_balanced_tags(&escaped);
    }

    #[test]
    fn formats_fenced_and_indented_code_and_unclosed_fence() {
        let html = markdown_to_telegram_html("```rust\nfn main() { println!(\"<hi> &\"); }\n```");
        assert_eq!(
            html,
            "<pre><code class=\"language-rust\">fn main() { println!(\"&lt;hi&gt; &amp;\"); }\n</code></pre>"
        );
        assert_balanced_tags(&html);

        let sanitized = markdown_to_telegram_html("```rust\" onclick=\"x\nbody\n```");
        assert!(sanitized.contains("class=\"language-rust\""), "{sanitized}");
        assert!(!sanitized.contains("onclick"), "{sanitized}");
        assert!(!sanitized.contains("script"), "{sanitized}");
        assert_balanced_tags(&sanitized);

        let unclosed = markdown_to_telegram_html("```python\nprint('<x>')\nstill");
        assert_eq!(
            unclosed,
            "<pre><code class=\"language-python\">print('&lt;x&gt;')\nstill</code></pre>"
        );
        assert_balanced_tags(&unclosed);

        let plain = markdown_to_telegram_html("```\n<b>&\n```");
        assert_eq!(plain, "<pre>&lt;b&gt;&amp;\n</pre>");
        assert_balanced_tags(&plain);

        let indented = markdown_to_telegram_html("    let x = a < b;\n");
        assert_eq!(indented, "<pre>let x = a &lt; b;\n</pre>");
        assert_balanced_tags(&indented);
    }

    #[test]
    fn formats_headings_lists_and_blockquotes_without_unsupported_tags() {
        let html = markdown_to_telegram_html(
            "# Title\n\n- one\n- two\n\n1. first\n2. second\n\n> quoted\n> line\n",
        );
        assert_eq!(
            html,
            "<b>Title</b>\n\n• one\n• two\n\n1. first\n2. second\n\n<blockquote>quoted\nline</blockquote>"
        );
        assert_balanced_tags(&html);
        for unsupported in ["<h1", "<ul", "<ol", "<li", "<p", "<blockquote expandable"] {
            assert!(!html.contains(unsupported), "{unsupported} in {html}");
        }
    }

    #[test]
    fn handles_plain_unicode_tables_images_and_footnotes_generically() {
        assert_eq!(
            markdown_to_telegram_html("Привет, мир! 😀"),
            "Привет, мир! 😀"
        );
        assert_eq!(
            markdown_to_telegram_html("line one\nline two"),
            "line one\nline two"
        );
        let table = markdown_to_telegram_html("| a | b |\n|---|---|\n| 1 | <2> |\n\n[^1]: note");
        assert!(!table.contains("<table"), "{table}");
        assert!(!table.contains("<td"), "{table}");
        assert!(table.contains("&lt;2&gt;"), "{table}");
        assert!(table.contains("note"), "{table}");
        assert_balanced_tags(&table);
        let footnote = markdown_to_telegram_html("Text[^1]\n\n[^1]: footnote body");
        assert!(footnote.contains("[^1]"), "{footnote}");
        assert!(footnote.contains("footnote body"), "{footnote}");
        assert_balanced_tags(&footnote);

        let image = markdown_to_telegram_html("![alt text](https://example.com/x.png)");
        assert!(!image.contains("<img"), "{image}");
        assert!(image.contains("alt text"), "{image}");
        assert_balanced_tags(&image);
    }

    #[test]
    fn split_prefers_paragraph_line_space_and_hard_boundaries() {
        assert!(split_for_telegram("", 10).is_empty());
        assert_eq!(split_for_telegram("short", 10), vec!["short".to_owned()]);
        assert_eq!(
            split_for_telegram("abc", 0),
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
        );
        assert_eq!(
            split_for_telegram("aa\n\nbb", 4),
            vec!["aa\n\n".to_owned(), "bb".to_owned()]
        );
        assert_eq!(
            split_for_telegram("aa\nbb\ncc", 4),
            vec!["aa\n".to_owned(), "bb\n".to_owned(), "cc".to_owned()]
        );
        assert_eq!(
            split_for_telegram("aa bb cc", 4),
            vec!["aa ".to_owned(), "bb ".to_owned(), "cc".to_owned()]
        );
        assert_eq!(
            split_for_telegram("abcdefgh", 3),
            vec!["abc".to_owned(), "def".to_owned(), "gh".to_owned()]
        );
        let crlf = split_for_telegram("aa\r\nbb", 4);
        assert_eq!(crlf, vec!["aa\n".to_owned(), "bb".to_owned()]);
    }

    #[test]
    fn split_respects_utf16_units_and_never_splits_scalars() {
        let emoji = "😀".repeat(5);
        let chunks = split_for_telegram(&emoji, 3);
        assert_eq!(chunks.len(), 5);
        assert_eq!(chunks.concat(), emoji);
        assert_chunks_within(&chunks, 3);

        let mixed = "a😀b";
        assert_eq!(
            split_for_telegram(mixed, 3),
            vec!["a😀".to_owned(), "b".to_owned()]
        );
        let cyrillic = "Привет мир! ".repeat(4);
        let chunks = split_for_telegram(&cyrillic, 10);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), cyrillic);
        assert_chunks_within(&chunks, 10);
    }

    #[test]
    fn split_closes_and_reopens_fences_at_exact_budget() {
        let markdown = "```rust\nline1\nline2\n```\n";
        let chunks = split_for_telegram(markdown, 17);
        assert_eq!(
            chunks,
            vec![
                "```rust\nline1\n```".to_owned(),
                "```rust\nline2\n```".to_owned()
            ]
        );
        assert_chunks_within(&chunks, 17);
        for chunk in &chunks {
            assert_balanced_code_fences(chunk);
            assert_balanced_tags(&markdown_to_telegram_html(chunk));
        }
    }

    #[test]
    fn split_handles_long_single_code_line_with_close_reopen() {
        let code = "a".repeat(120);
        let markdown = format!("```rust\n{code}\n```");
        let chunks = split_for_telegram(&markdown, 30);
        assert!(chunks.len() > 2);
        assert_chunks_within(&chunks, 30);
        let mut joined = String::new();
        for chunk in &chunks {
            assert_balanced_code_fences(chunk);
            assert_balanced_tags(&markdown_to_telegram_html(chunk));
            assert!(chunk.starts_with("```rust\n"), "chunk: {chunk:?}");
            assert!(chunk.ends_with("```"), "chunk: {chunk:?}");
            let inner = chunk
                .strip_prefix("```rust\n")
                .and_then(|rest| rest.strip_suffix("```"))
                .expect("fence wrapper");
            joined.push_str(inner.trim_end_matches('\n'));
        }
        assert_eq!(joined, code);
    }

    #[test]
    fn split_handles_multiple_fences_and_unclosed_fences() {
        let markdown =
            "before\n\n```rust\nfn a() {}\nfn b() {}\n```\n\nafter\n\n```json\n{\"a\":1}\n```";
        for budget in [18, 24, 32, 48] {
            let chunks = split_for_telegram(markdown, budget);
            assert!(!chunks.is_empty());
            assert_chunks_within(&chunks, budget);
            for chunk in &chunks {
                assert_balanced_code_fences(chunk);
                assert_balanced_tags(&markdown_to_telegram_html(chunk));
            }
        }

        let unclosed = format!("```python\n{}still open", "print('x')\n".repeat(20));
        let chunks = split_for_telegram(&unclosed, 60);
        assert!(chunks.len() > 1);
        assert_chunks_within(&chunks, 60);
        for chunk in &chunks {
            assert_balanced_code_fences(chunk);
            let html = markdown_to_telegram_html(chunk);
            assert!(
                html.starts_with("<pre><code class=\"language-python\">"),
                "{html}"
            );
            assert!(html.ends_with("</code></pre>"), "{html}");
            assert_balanced_tags(&html);
        }
        assert!(chunks.last().expect("chunks").contains("still open"));
    }

    #[test]
    fn split_handles_long_fence_language_within_budget() {
        let language = "lang".repeat(40);
        let markdown = format!("```{language}\nlet x = 1;\n```\n");
        let chunks = split_for_telegram(&markdown, 64);
        assert!(!chunks.is_empty());
        assert_chunks_within(&chunks, 64);
        for chunk in &chunks {
            assert_balanced_code_fences(chunk);
            assert_balanced_tags(&markdown_to_telegram_html(chunk));
        }
        assert!(chunks[0].starts_with("```lang"), "{:?}", chunks[0]);
        assert!(
            !chunks[0].contains(&language),
            "long language should be truncated"
        );
    }
}
