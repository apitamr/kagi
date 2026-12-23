//! `:` commands and their ranges (`%`, `.`, `$`, `n`, `'a`, `'<,'>`, `+n`/`-n`).

use std::ops::RangeInclusive;

use super::{
    Host, Input, Key, Vim, VimEvent,
    registers::{Register, RegisterKind},
    search,
};
use crate::components::editor::doc::Doc;

impl Vim {
    #[allow(clippy::too_many_lines)] // One arm per command.
    pub(super) fn run_ex(&mut self, line: &str, doc: &mut Doc, host: &mut dyn Host) {
        // Trailing blanks matter to `:normal`, so only the start is trimmed.
        let line = line.trim_start_matches([':', ' ']);
        if line.trim().is_empty() {
            return;
        }
        let (range, rest) = match self.parse_range(line, doc) {
            Ok(parsed) => parsed,
            Err(message) => {
                self.set_message(message, true);
                return;
            }
        };
        let rest = rest.trim_start();
        let name_len = if let Some(shift @ ('>' | '<')) = rest.chars().next() {
            rest.len() - rest.trim_start_matches(shift).len()
        } else if rest.starts_with('&') {
            1
        } else {
            rest.find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len())
        };
        let (name, mut args) = rest.split_at(name_len);
        let bang = args.starts_with('!');
        if bang {
            args = &args[1..];
        }
        let raw_args = args.strip_prefix(' ').unwrap_or(args);
        let args = args.trim();
        let current = doc.buffer.row(doc.head());
        let rows = range.clone().unwrap_or(current..=current);

        doc.begin();
        match name {
            "" => {
                if let Some(range) = range {
                    let row = (*range.end()).min(doc.buffer.last_row());
                    doc.set_cursor(doc.buffer.first_non_blank(row));
                }
            }
            "w" | "write" | "up" | "update" | "wa" | "wall" => host.event(VimEvent::Write),
            "q" | "quit" | "qa" | "qall" | "quita" | "quitall" | "clo" | "close" => {
                host.event(VimEvent::Quit { force: bang });
            }
            "wq" | "x" | "xit" | "exi" | "exit" | "wqa" | "wqall" | "xa" | "xall" => {
                host.event(VimEvent::Write);
                host.event(VimEvent::Quit { force: bang });
            }
            "s" | "su" | "substitute" => self.substitute(doc, rows, args),
            "&" => {
                let keep_flags = args.starts_with('&');
                self.repeat_substitute(doc, rows, keep_flags);
            }
            "g" | "gl" | "global" | "v" | "vg" | "vglobal" => {
                let rows = range.unwrap_or(0..=doc.buffer.last_row());
                self.global(doc, host, rows, raw_args, bang || name.starts_with('v'));
            }
            "norm" | "normal" => self.normal_command(doc, host, rows, raw_args),
            "m" | "mo" | "move" => self.move_lines(doc, rows, args, false),
            "t" | "co" | "copy" => self.move_lines(doc, rows, args, true),
            "d" | "de" | "delete" => {
                let register = args.chars().next();
                let range = self.lines_range(doc, &rows);
                let cursor = range.start;
                self.apply(
                    doc,
                    host,
                    super::Operator::Delete,
                    range,
                    true,
                    register,
                    cursor,
                );
            }
            "y" | "ya" | "yank" => {
                let text = doc.buffer.slice(self.lines_range(doc, &rows)).to_owned();
                let text = if text.ends_with('\n') {
                    text
                } else {
                    format!("{text}\n")
                };
                let register = Register {
                    text,
                    kind: RegisterKind::Line,
                };
                self.registers
                    .store(args.chars().next(), register, false, host);
                self.yanked = vec![self.lines_range(doc, &rows)];
            }
            ">" | "<" | ">>" | "<<" => {
                let times = name.len();
                for _ in 0..times {
                    doc.indent_rows(rows.clone(), name.starts_with('<'));
                }
                doc.set_cursor(doc.buffer.first_non_blank(*rows.end()));
            }
            "j" | "join" => {
                let last = if range.is_some() && rows.start() != rows.end() {
                    *rows.end()
                } else {
                    rows.start() + 1
                };
                self.join(doc, *rows.start(), last, !bang);
            }
            "sor" | "sort" => {
                let rows = range.unwrap_or(0..=doc.buffer.last_row());
                self.sort(doc, rows, bang, args);
            }
            "noh" | "nohl" | "nohlsearch" => self.hlsearch = false,
            "u" | "un" | "undo" => {
                if let Some(at) = doc.undo() {
                    doc.set_cursor(doc.clamp(at));
                }
            }
            "red" | "redo" => {
                if let Some(at) = doc.redo() {
                    doc.set_cursor(doc.clamp(at));
                }
            }
            "se" | "set" => self.set_options(doc, host, args),
            "Format" | "Fmt" => {
                let rows = range.map(|rows| (*rows.start(), *rows.end()));
                host.event(VimEvent::Format(rows));
            }
            _ if self.map_command(name, raw_args, bang) => {}
            _ => self.set_message(
                format!("E492: Not an editor command: {}", line.trim_end()),
                true,
            ),
        }
        doc.end();
    }

    /// Parses a leading `[range]`. Rows are 0-based and clamped.
    fn parse_range<'a>(
        &self,
        line: &'a str,
        doc: &Doc,
    ) -> Result<(Option<RangeInclusive<usize>>, &'a str), String> {
        let last = doc.buffer.last_row();
        if let Some(rest) = line.strip_prefix('%') {
            return Ok((Some(0..=last), rest));
        }
        let (first, rest) = self.parse_address(line, doc)?;
        let Some(first) = first else {
            return Ok((None, rest));
        };
        if let Some(after) = rest.strip_prefix([',', ';']) {
            let (second, rest) = self.parse_address(after, doc)?;
            let second = second.unwrap_or(first);
            let (a, b) = (first.min(second), first.max(second));
            return Ok((Some(a.min(last)..=b.min(last)), rest));
        }
        Ok((Some(first.min(last)..=first.min(last)), rest))
    }

    fn parse_address<'a>(
        &self,
        text: &'a str,
        doc: &Doc,
    ) -> Result<(Option<usize>, &'a str), String> {
        let current = doc.buffer.row(doc.head());
        let mut rest = text;
        let mut row: Option<isize> = None;
        let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        if let Some(r) = rest.strip_prefix('.') {
            row = Some(current.cast_signed());
            rest = r;
        } else if let Some(r) = rest.strip_prefix('$') {
            row = Some(doc.buffer.last_row().cast_signed());
            rest = r;
        } else if let Some(mark) = rest.strip_prefix('\'').and_then(|r| r.chars().next()) {
            let r = &rest[1 + mark.len_utf8()..];
            let Some(offset) = self.mark_offset(doc, mark) else {
                return Err("E20: Mark not set".into());
            };
            row = Some(doc.buffer.row(offset).cast_signed());
            rest = r;
        } else {
            let len = digits(rest);
            if len > 0 {
                let n: isize = rest[..len]
                    .parse()
                    .map_err(|_| "E16: Invalid range".to_string())?;
                row = Some(n - 1);
                rest = &rest[len..];
            }
        }
        while let Some(sign) = rest.chars().next().filter(|c| *c == '+' || *c == '-') {
            let after = &rest[1..];
            let len = digits(after);
            let n: isize = if len == 0 {
                1
            } else {
                after[..len].parse().unwrap_or(1)
            };
            let base = row.unwrap_or(current.cast_signed());
            row = Some(if sign == '+' { base + n } else { base - n });
            rest = &after[len..];
        }
        Ok((row.map(|row| row.max(0) as usize), rest))
    }

    fn lines_range(&self, doc: &Doc, rows: &RangeInclusive<usize>) -> std::ops::Range<usize> {
        doc.buffer.line_start(*rows.start())..doc.buffer.next_line_start(*rows.end())
    }

    /// `:s/pattern/replacement/flags` over `rows`.
    fn substitute(&mut self, doc: &mut Doc, rows: RangeInclusive<usize>, args: &str) {
        let mut chars = args.chars();
        let Some(delim) = chars
            .next()
            .filter(|c| !c.is_alphanumeric() && *c != '\\' && *c != ' ')
        else {
            self.set_message("E488: Trailing characters", true);
            return;
        };
        let parts = split_escaped(chars.as_str(), delim);
        let pattern = parts.first().cloned().unwrap_or_default();
        let replacement = parts.get(1).cloned().unwrap_or_default();
        let flags = parts.get(2).cloned().unwrap_or_default();
        self.substitute_with(doc, rows, pattern, &replacement, &flags);
    }

    /// `&`/`:&`: the last `:s` again on `rows`, with its flags if `keep_flags`.
    pub(super) fn repeat_substitute(
        &mut self,
        doc: &mut Doc,
        rows: RangeInclusive<usize>,
        keep_flags: bool,
    ) {
        let Some((pattern, replacement, flags)) = self.last_substitute.clone() else {
            self.set_message("E35: No previous regular expression", true);
            return;
        };
        let flags = if keep_flags { flags } else { String::new() };
        doc.begin();
        self.substitute_with(doc, rows, pattern, &replacement, &flags);
        doc.end();
    }

    fn substitute_with(
        &mut self,
        doc: &mut Doc,
        rows: RangeInclusive<usize>,
        pattern: String,
        replacement: &str,
        flags: &str,
    ) {
        let pattern = if pattern.is_empty() {
            let Some(last) = self.search_pattern.clone() else {
                self.set_message("E35: No previous regular expression", true);
                return;
            };
            last
        } else {
            pattern
        };
        let source = match (flags.contains('i'), flags.contains('I')) {
            (true, _) => format!("{pattern}\\c"),
            (_, true) => format!("{pattern}\\C"),
            _ => pattern.clone(),
        };
        let Some(regex) = search::compile(&source) else {
            self.set_message(format!("E383: Invalid search string: {pattern}"), true);
            return;
        };
        self.search_pattern = Some(pattern.clone());
        self.last_substitute = Some((pattern.clone(), replacement.to_owned(), flags.to_owned()));
        let replacement = search::replacement(replacement);
        let global = flags.contains('g');
        let (mut substitutions, mut lines, mut last_row) = (0, 0, None);
        for row in rows.rev() {
            let (start, end) = (doc.buffer.line_start(row), doc.buffer.line_end(row));
            let line = doc.buffer.slice(start..end).to_owned();
            let count = if global {
                regex.find_iter(&line).count()
            } else {
                usize::from(regex.is_match(&line))
            };
            if count == 0 {
                continue;
            }
            let replaced = if global {
                regex.replace_all(&line, replacement.as_str())
            } else {
                regex.replace(&line, replacement.as_str())
            };
            doc.edit(start..end, &replaced);
            substitutions += count;
            lines += 1;
            last_row.get_or_insert(row);
        }
        match last_row {
            None => self.set_message(format!("E486: Pattern not found: {pattern}"), true),
            Some(row) => {
                let row = row.min(doc.buffer.last_row());
                doc.set_cursor(doc.buffer.first_non_blank(row));
                if substitutions > 1 {
                    let s = |n: usize| if n == 1 { "" } else { "s" };
                    self.set_message(
                        format!(
                            "{substitutions} substitution{} on {lines} line{}",
                            s(substitutions),
                            s(lines)
                        ),
                        false,
                    );
                }
            }
        }
    }

    /// `:sort[!] [i] [u] [n]`.
    fn sort(&mut self, doc: &mut Doc, rows: RangeInclusive<usize>, reverse: bool, args: &str) {
        let range = self.lines_range(doc, &rows);
        let text = doc.buffer.slice(range.clone());
        let trailing_newline = text.ends_with('\n');
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let ignore_case = args.contains('i');
        let numeric = args.contains('n');
        let key = |line: &String| -> (i64, String) {
            let number = if numeric {
                line.trim_start()
                    .split(|c: char| !c.is_ascii_digit() && c != '-')
                    .find(|s| !s.is_empty())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(i64::MIN)
            } else {
                0
            };
            let text = if ignore_case {
                line.to_lowercase()
            } else {
                line.clone()
            };
            (number, text)
        };
        lines.sort_by_key(key);
        if args.contains('u') {
            lines.dedup_by(|a, b| key(a) == key(b));
        }
        if reverse {
            lines.reverse();
        }
        let mut sorted = lines.join("\n");
        if trailing_newline {
            sorted.push('\n');
        }
        doc.edit(range.clone(), &sorted);
        doc.set_cursor(range.start);
    }

    fn set_options(&mut self, doc: &mut Doc, host: &mut dyn Host, args: &str) {
        for option in args.split_whitespace() {
            let (name, value) = option
                .split_once('=')
                .map_or((option, None), |(n, v)| (n, Some(v)));
            match (name, value) {
                ("nu" | "number", None) => host.event(VimEvent::LineNumbers(true)),
                ("nonu" | "nonumber", None) => host.event(VimEvent::LineNumbers(false)),
                ("rnu" | "relativenumber", None) => host.event(VimEvent::RelativeLineNumbers(true)),
                ("nornu" | "norelativenumber", None) => {
                    host.event(VimEvent::RelativeLineNumbers(false));
                }
                ("et" | "expandtab", None) => doc.hard_tabs = false,
                ("wrap", None) => host.event(VimEvent::SoftWrap(true)),
                ("nowrap", None) => host.event(VimEvent::SoftWrap(false)),
                ("tw" | "textwidth", Some(value)) => match value.parse::<usize>() {
                    Ok(width) if width > 0 => doc.text_width = width,
                    _ => self.set_message(format!("E521: Number required after =: {option}"), true),
                },
                ("noet" | "noexpandtab", None) => doc.hard_tabs = true,
                ("hls" | "hlsearch", None) => self.hlsearch = true,
                ("nohls" | "nohlsearch", None) => self.hlsearch = false,
                ("ts" | "tabstop" | "sw" | "shiftwidth" | "sts" | "softtabstop", Some(value)) => {
                    match value.parse::<usize>() {
                        Ok(size) if (1..=16).contains(&size) => doc.tab_size = size,
                        _ => self
                            .set_message(format!("E521: Number required after =: {option}"), true),
                    }
                }
                _ => {
                    self.set_message(format!("E518: Unknown option: {option}"), true);
                    return;
                }
            }
        }
    }
}

impl Vim {
    /// `:g/pattern/command` (`:v` and `:g!` invert), its lines marked before any runs.
    fn global(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        rows: RangeInclusive<usize>,
        args: &str,
        invert: bool,
    ) {
        let mut chars = args.chars();
        let Some(delim) = chars
            .next()
            .filter(|c| !c.is_alphanumeric() && *c != '\\' && *c != ' ')
        else {
            self.set_message("E476: Invalid command", true);
            return;
        };
        let (pattern, command) = split_first_escaped(chars.as_str(), delim);
        let pattern = if pattern.is_empty() {
            let Some(last) = self.search_pattern.clone() else {
                self.set_message("E35: No previous regular expression", true);
                return;
            };
            last
        } else {
            pattern
        };
        let Some(regex) = search::compile(&pattern) else {
            self.set_message(format!("E383: Invalid search string: {pattern}"), true);
            return;
        };
        self.search_pattern = Some(pattern);
        let command = command.trim_start().to_owned();
        let starts: Vec<usize> = rows
            .filter(|&row| regex.is_match(doc.buffer.line(row)) != invert)
            .map(|row| doc.buffer.line_start(row))
            .collect();
        let ids: Vec<_> = starts.into_iter().map(|start| doc.anchor(start)).collect();
        for id in ids {
            /*
             * A line an earlier command deleted collapses onto the next
             * one; only run where the line still qualifies.
             */
            if let Some(at) = doc.anchor_offset(id) {
                let row = doc.buffer.row(at);
                if !command.trim().is_empty() && regex.is_match(doc.buffer.line(row)) != invert {
                    doc.set_cursor(doc.buffer.line_start(row));
                    self.run_ex(&command, doc, host);
                }
            }
            doc.drop_anchor(id);
        }
    }

    /**
     * `:normal {keys}`: types `keys` in normal mode on each line of `rows`.
     * An unfinished command is dropped and insert mode left after each.
     */
    fn normal_command(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        rows: RangeInclusive<usize>,
        keys: &str,
    ) {
        let keys = Key::parse(keys);
        let ids: Vec<_> = rows
            .map(|row| {
                let start = doc.buffer.line_start(row);
                doc.anchor(start)
            })
            .collect();
        // The typed `:normal` line is what a macro records, not its keys.
        self.macro_depth += 1;
        for id in ids {
            if let Some(at) = doc.anchor_offset(id) {
                doc.set_cursor(at);
                self.feed_keys(&keys, doc, host);
                if self.cmdline.is_some() {
                    self.cancel_cmdline(doc);
                }
                if self.is_inserting() {
                    self.dispatch(Input::Key(Key::Esc), doc, host);
                }
                if self.mode.visual().is_some() {
                    self.exit_visual(doc);
                }
                self.pending.clear();
            }
            doc.drop_anchor(id);
        }
        self.macro_depth -= 1;
    }

    /**
     * `:m {address}` moves `rows` below the address line (`0`: to the
     * top); `:t`/`:co` copies them there.
     */
    fn move_lines(&mut self, doc: &mut Doc, rows: RangeInclusive<usize>, args: &str, copy: bool) {
        let args = args.trim();
        let dest = if args == "0" {
            None
        } else {
            let Ok((Some(row), _)) = self.parse_address(args, doc) else {
                self.set_message("E14: Invalid address", true);
                return;
            };
            Some(row.min(doc.buffer.last_row()))
        };
        let (first, last) = (*rows.start(), *rows.end());
        let count = last - first + 1;
        if copy {
            let block: Vec<String> = rows.map(|row| doc.buffer.line(row).to_owned()).collect();
            let block = block.join("\n");
            let last_row = doc.buffer.last_row();
            match dest {
                None => doc.edit(0..0, &format!("{block}\n")),
                Some(row) if row == last_row => {
                    let end = doc.buffer.len();
                    doc.edit(end..end, &format!("\n{block}"));
                }
                Some(row) => {
                    let at = doc.buffer.next_line_start(row);
                    doc.edit(at..at, &format!("{block}\n"));
                }
            }
            let target = dest.map_or(0, |row| row + 1) + count - 1;
            doc.set_cursor(doc.buffer.first_non_blank(target));
            return;
        }
        if let Some(row) = dest
            && row >= first
            && row <= last
        {
            if row != last {
                self.set_message("E134: Cannot move a range of lines into itself", true);
            }
            return;
        }
        let lo = dest.map_or(0, |row| row.min(first));
        let hi = dest.map_or(last, |row| row.max(last));
        let mut lines: Vec<String> = (lo..=hi)
            .map(|row| doc.buffer.line(row).to_owned())
            .collect();
        let moved: Vec<String> = lines.drain(first - lo..=last - lo).collect();
        let insert_at = match dest {
            None => 0,
            Some(row) if row < first => row - lo + 1,
            Some(row) => row - lo + 1 - count,
        };
        let target = lo + insert_at + count - 1;
        lines.splice(insert_at..insert_at, moved);
        let range = doc.buffer.line_start(lo)..doc.buffer.line_end(hi);
        doc.edit(range, &lines.join("\n"));
        doc.set_cursor(doc.buffer.first_non_blank(target));
    }
}

/**
 * The text up to the first unescaped `delim` (with `\{delim}` unescaped),
 * and the rest after it.
 */
fn split_first_escaped(text: &str, delim: char) -> (String, &str) {
    let mut out = String::new();
    let mut chars = text.char_indices();
    while let Some((ix, c)) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some((_, next)) if next == delim => out.push(next),
                Some((_, next)) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            }
        } else if c == delim {
            return (out, &text[ix + c.len_utf8()..]);
        } else {
            out.push(c);
        }
    }
    (out, "")
}

/**
 * Splits on unescaped `delim`, turning `\{delim}` into `delim` and
 * keeping other escapes for the regex.
 */
fn split_escaped(text: &str, delim: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let part = parts.last_mut().expect("at least one part");
        if c == '\\' {
            match chars.next() {
                Some(next) if next == delim => part.push(next),
                Some(next) => {
                    part.push('\\');
                    part.push(next);
                }
                None => part.push('\\'),
            }
        } else if c == delim {
            parts.push(String::new());
        } else {
            part.push(c);
        }
    }
    parts
}
