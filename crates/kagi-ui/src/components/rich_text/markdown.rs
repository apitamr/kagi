/*!
 * Markdown import and export for [`RichDocument`].
 *
 * The dialect is `CommonMark`'s common core plus GFM task lists and
 * strikethrough: `#`-`###` headings, `-`/`*`/`+` and `1.` lists (two spaces
 * or a tab per level), `- [ ]`/`- [x]` tasks, `>` quotes, fenced code,
 * `---` rules, `**bold**`, `*italic*`/`_italic_`, `~~strike~~`, `` `code` ``,
 * `[text](url)` and `<u>underline</u>`. A backslash at a line's end (or two
 * trailing spaces) is a line break inside the block; a line holding only
 * `<br>` is an empty paragraph. Export escapes punctuation that would
 * otherwise read as markup, so a document survives a round trip.
 */

use gpui::SharedString;

use super::doc::{Block, BlockKind, InlineStyle, RichDocument};

impl RichDocument {
    /// The document as Markdown.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let blocks = self.blocks();
        for (ix, block) in blocks.iter().enumerate() {
            if ix > 0 {
                /*
                 * List items sit on consecutive lines; everything else is
                 * separated by a blank line.
                 */
                let tight = block.kind.is_list() && blocks[ix - 1].kind.is_list();
                out.push_str(if tight { "\n" } else { "\n\n" });
            }
            write_block(&mut out, self, ix, block);
        }
        out.push('\n');
        out
    }
}

fn write_block(out: &mut String, doc: &RichDocument, ix: usize, block: &Block) {
    let indent = "  ".repeat(usize::from(block.indent));
    let prefix = match block.kind {
        BlockKind::Paragraph => String::new(),
        BlockKind::Heading(level) => format!("{} ", "#".repeat(usize::from(level.clamp(1, 3)))),
        BlockKind::Bullet => format!("{indent}- "),
        BlockKind::Numbered => format!("{indent}{}. ", doc.list_number(ix)),
        BlockKind::Todo { checked } => {
            format!("{indent}- [{}] ", if checked { 'x' } else { ' ' })
        }
        BlockKind::Quote => "> ".into(),
        BlockKind::Code => {
            let fence = if block.text.contains("```") {
                "````"
            } else {
                "```"
            };
            out.push_str(fence);
            out.push('\n');
            out.push_str(&block.text);
            out.push('\n');
            out.push_str(fence);
            return;
        }
        BlockKind::Divider => {
            out.push_str("---");
            return;
        }
    };
    if block.text.is_empty() && block.kind == BlockKind::Paragraph {
        out.push_str("<br>");
        return;
    }
    // Continuation lines line up under the marker's text (quotes repeat it).
    let continuation = match block.kind {
        BlockKind::Quote => "> ".to_string(),
        kind if kind.is_list() => " ".repeat(prefix.len()),
        _ => String::new(),
    };
    out.push_str(&prefix);
    let inline = inline_markdown(block);
    let mut lines = inline.split('\n').peekable();
    let mut first = true;
    while let Some(line) = lines.next() {
        if !first {
            out.push_str(&continuation);
        }
        first = false;
        let line = if block.kind == BlockKind::Paragraph {
            escape_line_start(line)
        } else {
            line.to_string()
        };
        out.push_str(&line);
        if lines.peek().is_some() {
            out.push_str("\\\n");
        }
    }
}

fn escape_line_start(line: &str) -> String {
    let trimmed = line.trim_start();
    let starts_block = trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with("- ")
        || trimmed.starts_with("+ ")
        || trimmed == "---"
        || trimmed == "<br>"
        || numbered_marker(trimmed).is_some();
    if starts_block {
        let lead = line.len() - trimmed.len();
        // A digit run can't be escaped; escape the dot after it instead.
        if let Some(digits) = numbered_marker(trimmed) {
            return format!(
                "{}{}\\{}",
                &line[..lead],
                &trimmed[..digits],
                &trimmed[digits..]
            );
        }
        format!("{}\\{}", &line[..lead], trimmed)
    } else {
        line.to_string()
    }
}

/**
 * The inline Markdown for a block's spans, opening and closing markers as
 * styles change so nested marks stay balanced.
 */
fn inline_markdown(block: &Block) -> String {
    let mut out = String::new();
    let mut open: Vec<Marker> = Vec::new();
    let mut link: Option<SharedString> = None;
    for (range, style) in block.runs() {
        let text = &block.text[range];
        let wanted = markers(style);
        // Close back to the longest prefix still wanted (and the link).
        let keep = if style.link == link {
            open.iter().zip(&wanted).take_while(|(a, b)| a == b).count()
        } else {
            0
        };
        while open.len() > keep {
            out.push_str(open.pop().expect("non-empty").close());
        }
        if style.link != link {
            if let Some(url) = link.take() {
                out.push_str("](");
                out.push_str(&escape_url(&url));
                out.push(')');
            }
            if let Some(url) = &style.link {
                out.push('[');
                link = Some(url.clone());
            }
        }
        for marker in &wanted[open.len()..] {
            out.push_str(marker.open());
            open.push(*marker);
        }
        if style.code {
            out.push_str(&code_span(text));
        } else {
            escape_inline(&mut out, text);
        }
    }
    while let Some(marker) = open.pop() {
        out.push_str(marker.close());
    }
    if let Some(url) = link {
        out.push_str("](");
        out.push_str(&escape_url(&url));
        out.push(')');
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Bold,
    Italic,
    Strike,
    Underline,
}

impl Marker {
    fn open(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "_",
            Self::Strike => "~~",
            Self::Underline => "<u>",
        }
    }

    fn close(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "_",
            Self::Strike => "~~",
            Self::Underline => "</u>",
        }
    }
}

fn markers(style: &InlineStyle) -> Vec<Marker> {
    let mut markers = Vec::new();
    if style.bold {
        markers.push(Marker::Bold);
    }
    if style.italic {
        markers.push(Marker::Italic);
    }
    if style.strike {
        markers.push(Marker::Strike);
    }
    if style.underline {
        markers.push(Marker::Underline);
    }
    markers
}

fn code_span(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for ch in text.chars() {
        if ch == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

fn escape_inline(out: &mut String, text: &str) {
    for ch in text.chars() {
        if matches!(ch, '\\' | '*' | '_' | '~' | '`' | '[' | ']' | '<') {
            out.push('\\');
        }
        out.push(ch);
    }
}

fn escape_url(url: &str) -> String {
    url.replace(' ', "%20").replace(')', "%29")
}

impl RichDocument {
    /**
     * Parses Markdown (see the module docs for what is understood;
     * anything else stays as text).
     */
    #[must_use]
    pub fn from_markdown(markdown: &str) -> Self {
        let (blocks, starts) = parse_blocks(markdown);
        let mut doc = Self::from_blocks(blocks);
        // Only a list's first item says where it starts.
        for (ix, start) in starts {
            if doc.list_number(ix) == 1 {
                doc.block_mut(ix).start = Some(start);
            }
        }
        doc
    }
}

/// The blocks, and the number written on each numbered item but those of a 1.
fn parse_blocks(markdown: &str) -> (Vec<Block>, Vec<(usize, usize)>) {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut blocks = Vec::new();
    let mut starts = Vec::new();
    /*
     * The block being continued by following lines, with its raw inline
     * Markdown (parsed when it ends).
     */
    let mut open: Option<(BlockKind, u8, String)> = None;
    let flush = |open: &mut Option<(BlockKind, u8, String)>, blocks: &mut Vec<Block>| {
        if let Some((kind, indent, raw)) = open.take() {
            blocks.push(Block::styled(kind, parse_inline(raw.trim_end())).indented(indent));
        }
    };

    let mut ix = 0;
    while ix < lines.len() {
        let line = lines[ix];
        ix += 1;
        let trimmed = line.trim();

        if trimmed.is_empty() {
            flush(&mut open, &mut blocks);
            continue;
        }
        if let Some(fence) = code_fence(trimmed) {
            flush(&mut open, &mut blocks);
            let mut body = Vec::new();
            while ix < lines.len() && !lines[ix].trim_start().starts_with(fence) {
                body.push(lines[ix]);
                ix += 1;
            }
            ix += 1; // the closing fence
            blocks.push(Block::new(BlockKind::Code, body.join("\n")));
            continue;
        }
        if is_rule(trimmed) {
            flush(&mut open, &mut blocks);
            blocks.push(Block::new(BlockKind::Divider, ""));
            continue;
        }
        if trimmed == "<br>" {
            flush(&mut open, &mut blocks);
            blocks.push(Block::default());
            continue;
        }
        if let Some((level, rest)) = heading(trimmed) {
            flush(&mut open, &mut blocks);
            blocks.push(Block::styled(BlockKind::Heading(level), parse_inline(rest)));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if let Some((BlockKind::Quote, _, raw)) = &mut open {
                join_line(raw, rest);
            } else {
                flush(&mut open, &mut blocks);
                open = Some((BlockKind::Quote, 0, rest.to_string()));
            }
            continue;
        }
        if let Some((kind, indent, rest)) = list_item(line) {
            flush(&mut open, &mut blocks);
            let number = numbered_marker(trimmed).and_then(|digits| trimmed[..digits].parse().ok());
            let goes_on = blocks
                .last()
                .is_some_and(|last: &Block| last.kind == kind && last.indent == indent);
            if let Some(number) = number.filter(|number| *number != 1 && !goes_on) {
                starts.push((blocks.len(), number));
            }
            open = Some((kind, indent, rest.to_string()));
            continue;
        }
        match &mut open {
            Some((BlockKind::Quote, ..)) | None => {
                flush(&mut open, &mut blocks);
                open = Some((BlockKind::Paragraph, 0, line.trim_start().to_string()));
            }
            Some((_, _, raw)) => join_line(raw, line),
        }
    }
    flush(&mut open, &mut blocks);
    (blocks, starts)
}

/**
 * Adds a continuation line: a hard break (trailing `\` or two spaces)
 * keeps a newline, otherwise lines join with a space.
 */
fn join_line(raw: &mut String, line: &str) {
    if let Some(stripped) = raw.strip_suffix('\\')
        && !stripped.ends_with('\\')
    {
        raw.truncate(stripped.len());
        raw.push('\n');
        raw.push_str(line.trim_start());
        return;
    }
    if raw.ends_with("  ") {
        let len = raw.trim_end().len();
        raw.truncate(len);
        raw.push('\n');
    } else {
        raw.push(' ');
    }
    raw.push_str(line.trim_start());
}

fn code_fence(line: &str) -> Option<&'static str> {
    if line.starts_with("````") {
        Some("````")
    } else if line.starts_with("```") {
        Some("```")
    } else {
        None
    }
}

fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.chars().all(|ch| ch == '-')
            || compact.chars().all(|ch| ch == '*')
            || compact.chars().all(|ch| ch == '_'))
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.chars().take_while(|&ch| ch == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let level = u8::try_from(hashes.min(3)).unwrap_or(3);
    Some((level, rest.trim()))
}

/// Length of the digits in a `12. ` marker.
fn numbered_marker(line: &str) -> Option<usize> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    (digits > 0 && digits <= 9 && line[digits..].starts_with(". ")).then_some(digits)
}

fn list_item(line: &str) -> Option<(BlockKind, u8, &str)> {
    let mut width = 0;
    let mut lead = 0;
    for ch in line.chars() {
        match ch {
            ' ' => width += 1,
            '\t' => width += 2,
            _ => break,
        }
        lead += 1;
    }
    let indent = u8::try_from(width / 2).unwrap_or(u8::MAX);
    let body = &line[lead..];
    if let Some(digits) = numbered_marker(body) {
        return Some((BlockKind::Numbered, indent, &body[digits + 2..]));
    }
    let rest = body
        .strip_prefix("- ")
        .or_else(|| body.strip_prefix("* "))
        .or_else(|| body.strip_prefix("+ "))
        .or_else(|| (body == "-" || body == "*").then_some(""))?;
    for (marker, checked) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
        if let Some(rest) = rest.strip_prefix(marker) {
            return Some((BlockKind::Todo { checked }, indent, rest));
        }
    }
    for (marker, checked) in [("[ ]", false), ("[x]", true), ("[X]", true)] {
        if rest == marker {
            return Some((BlockKind::Todo { checked }, indent, ""));
        }
    }
    Some((BlockKind::Bullet, indent, rest))
}

fn parse_inline(raw: &str) -> Vec<(String, InlineStyle)> {
    let mut out = Vec::new();
    parse_inline_into(raw, &InlineStyle::default(), &mut out);
    out
}

fn push(out: &mut Vec<(String, InlineStyle)>, text: &str, style: &InlineStyle) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some((last, last_style)) if last_style == style => last.push_str(text),
        _ => out.push((text.to_string(), style.clone())),
    }
}

fn parse_inline_into(raw: &str, base: &InlineStyle, out: &mut Vec<(String, InlineStyle)>) {
    let mut style = base.clone();
    let mut ix = 0;
    let bytes = raw.as_bytes();
    while ix < raw.len() {
        let rest = &raw[ix..];
        if rest.starts_with('\\') && rest.len() > 1 {
            let ch = rest[1..].chars().next().expect("non-empty");
            if ch.is_ascii_punctuation() {
                push(out, &rest[1..=ch.len_utf8()], &style);
                ix += 1 + ch.len_utf8();
                continue;
            }
        }
        // Code spans: literal up to the same run of backticks.
        if rest.starts_with('`') {
            let ticks = rest.chars().take_while(|&ch| ch == '`').count();
            let fence = &rest[..ticks];
            if let Some(end) = rest[ticks..].find(fence) {
                let mut code = &rest[ticks..ticks + end];
                if code.len() >= 2 && code.starts_with(' ') && code.ends_with(' ') {
                    code = &code[1..code.len() - 1];
                }
                push(
                    out,
                    code,
                    &InlineStyle {
                        code: true,
                        ..style.clone()
                    },
                );
                ix += ticks + end + ticks;
                continue;
            }
        }
        if rest.starts_with('[')
            && style.link.is_none()
            && let Some((text, url, len)) = link(rest)
        {
            let inner = InlineStyle {
                link: Some(url.into()),
                ..style.clone()
            };
            parse_inline_into(text, &inner, out);
            ix += len;
            continue;
        }
        /*
         * Toggles: a marker flips its mark when it can close (the mark is
         * on) or when a closing marker follows (so stray ones stay text).
         */
        let toggle = [
            ("**", 0usize),
            ("__", 0),
            ("~~", 1),
            ("<u>", 2),
            ("</u>", 2),
            ("*", 3),
            ("_", 3),
        ]
        .into_iter()
        .find(|(marker, _)| rest.starts_with(marker));
        if let Some((marker, which)) = toggle {
            let on = match which {
                0 => style.bold,
                1 => style.strike,
                2 => style.underline,
                _ => style.italic,
            };
            let closer = match marker {
                "<u>" => "</u>",
                other => other,
            };
            let intraword_underscore = marker.starts_with('_')
                && ix > 0
                && bytes[ix - 1].is_ascii_alphanumeric()
                && rest[marker.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
            let valid = !intraword_underscore
                && match (on, marker) {
                    (true, "<u>") | (false, "</u>") => false,
                    (true, _) => true,
                    (false, _) => has_closer(&rest[marker.len()..], closer),
                };
            if valid {
                match which {
                    0 => style.bold = !on,
                    1 => style.strike = !on,
                    2 => style.underline = !on,
                    _ => style.italic = !on,
                }
                ix += marker.len();
                continue;
            }
        }
        let ch = rest.chars().next().expect("non-empty");
        push(out, &rest[..ch.len_utf8()], &style);
        ix += ch.len_utf8();
    }
}

/**
 * Whether `closer` occurs later (not escaped), with some
 * text before it (a single `*` doesn't match the start of a `**`).
 */
fn has_closer(rest: &str, closer: &str) -> bool {
    let mut ix = 0;
    while ix < rest.len() {
        let tail = &rest[ix..];
        if let Some(escaped) = tail.strip_prefix('\\') {
            ix += 1 + escaped.chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if tail.starts_with(closer) && ix > 0 {
            let single = closer.len() == 1;
            let doubled = single && tail[1..].starts_with(closer);
            if !doubled {
                return true;
            }
            ix += 2;
            continue;
        }
        ix += tail.chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// `[text](url)` at the start of `rest`: the text, the url and the length.
fn link(rest: &str) -> Option<(&str, String, usize)> {
    let mut depth = 0;
    let mut close = None;
    let mut chars = rest.char_indices();
    while let Some((ix, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(ix);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let after = &rest[close + 1..];
    let after = after.strip_prefix('(')?;
    let end = after.find(')')?;
    let url = after[..end].trim().replace("%20", " ").replace("%29", ")");
    Some((&rest[1..close], url, close + 1 + 1 + end + 1))
}
