/*!
 * Parse tree and highlighting for the editor's text.
 *
 * The tree is updated incrementally: every buffer edit is reported with
 * [`Syntax::edit`], and the text is reparsed lazily (reusing the old tree)
 * the next time highlights or nodes are asked for.
 *
 * In background mode (the editor view), a reparse gets a small time
 * budget; one that runs over (error recovery in broken code can take
 * hundreds of milliseconds on a big file) becomes a [`ParseJob`] for
 * another thread, and highlighting keeps using the previous tree, shifted
 * by the edits, until the job's tree arrives.
 */

use std::{
    ops::{ControlFlow, Range},
    time::{Duration, Instant},
};

use streaming_iterator::StreamingIterator;
use tree_sitter::{InputEdit, Node, ParseOptions, Parser, Point, QueryCursor, Tree};

use super::{
    buffer::EditInfo,
    language::{Grammar, Highlight, Language},
    statement_trees::StatementTrees,
};

/// How long a reparse may take on the calling (UI) thread.
const PARSE_BUDGET: Duration = Duration::from_millis(4);

pub(crate) struct Syntax {
    language: Language,
    parser: Option<Parser>,
    tree: Option<Tree>,
    stale: bool,
    /// Reparse within [`PARSE_BUDGET`], handing longer ones to a job.
    background: bool,
    /// A reparse ran over its budget; [`Self::take_job`] hands it out.
    needs_job: bool,
    /// Edits made while a job runs, replayed onto its tree.
    job_edits: Option<Vec<InputEdit>>,
    /**
     * Bumped when the text or language is replaced, so a job started
     * before can't install its tree.
     */
    generation: usize,
    /// SQL: a tree per statement where a blank line ends one.
    statements: StatementTrees,
}

/**
 * A parse to run off the UI thread ([`Self::run`]), then hand back with
 * [`Syntax::finish_job`].
 */
pub(crate) struct ParseJob {
    language: tree_sitter::Language,
    old_tree: Option<Tree>,
    text: String,
    generation: usize,
}

pub(crate) struct ParsedTree {
    tree: Option<Tree>,
    generation: usize,
}

impl ParseJob {
    pub fn run(self) -> ParsedTree {
        let mut parser = Parser::new();
        let tree = parser
            .set_language(&self.language)
            .ok()
            .and_then(|()| parser.parse(&self.text, self.old_tree.as_ref()));
        ParsedTree {
            tree,
            generation: self.generation,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Span {
    pub range: Range<usize>,
    pub highlight: Highlight,
}

/// Kinds of syntax node the `if`/`af`/`ic`/`ac` text objects select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeKind {
    Function,
    Class,
}

fn point((row, column): (usize, usize)) -> Point {
    Point { row, column }
}

impl Syntax {
    pub fn new(language: Language, text: &str) -> Self {
        let mut syntax = Self {
            language,
            parser: None,
            tree: None,
            stale: false,
            background: false,
            needs_job: false,
            job_edits: None,
            generation: 0,
            statements: StatementTrees::default(),
        };
        syntax.set_language(language, text);
        syntax
    }

    pub fn language(&self) -> Language {
        self.language
    }

    fn grammar(&self) -> Option<&'static Grammar> {
        self.language.grammar()
    }

    pub fn set_language(&mut self, language: Language, text: &str) {
        self.language = language;
        self.generation += 1;
        self.parser = self.grammar().and_then(|grammar| {
            let mut parser = Parser::new();
            parser.set_language(&grammar.language).ok()?;
            Some(parser)
        });
        self.reset(text);
    }

    /// Turns background mode on (see the module docs).
    pub fn set_background(&mut self, background: bool) {
        self.background = background;
    }

    /// Parses `text` from scratch (after it was replaced wholesale).
    pub fn reset(&mut self, text: &str) {
        self.tree = None;
        self.stale = true;
        self.needs_job = false;
        self.job_edits = None;
        self.generation += 1;
        self.statements.invalidate();
        self.reparse(text);
    }

    pub fn edit(&mut self, edit: &EditInfo) {
        let edit = InputEdit {
            start_byte: edit.start,
            old_end_byte: edit.old_end,
            new_end_byte: edit.new_end,
            start_position: point(edit.start_point),
            old_end_position: point(edit.old_end_point),
            new_end_position: point(edit.new_end_point),
        };
        if let Some(tree) = &mut self.tree {
            tree.edit(&edit);
        }
        if let Some(edits) = &mut self.job_edits {
            edits.push(edit);
        }
        self.stale = true;
        self.statements.invalidate();
    }

    fn reparse(&mut self, text: &str) {
        // While a job runs (or waits to), keep the shifted old tree.
        if !self.stale || self.needs_job || self.job_edits.is_some() {
            return;
        }
        let Some(parser) = &mut self.parser else {
            self.stale = false;
            return;
        };
        if !self.background {
            self.stale = false;
            self.tree = parser.parse(text, self.tree.as_ref());
            return;
        }
        let deadline = Instant::now() + PARSE_BUDGET;
        let mut progress = |_: &tree_sitter::ParseState| {
            if Instant::now() > deadline {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let bytes = text.as_bytes();
        let parsed = parser.parse_with_options(
            &mut |offset, _| &bytes[offset.min(bytes.len())..],
            self.tree.as_ref(),
            Some(ParseOptions::new().progress_callback(&mut progress)),
        );
        if let Some(tree) = parsed {
            self.tree = Some(tree);
            self.stale = false;
        } else {
            // Over budget: the rest happens off this thread.
            parser.reset();
            self.needs_job = true;
        }
    }

    /// A reparse that ran over its budget, to run on another thread.
    pub fn take_job(&mut self, text: &str) -> Option<ParseJob> {
        if !self.needs_job {
            return None;
        }
        self.needs_job = false;
        let grammar = self.grammar()?;
        self.job_edits = Some(Vec::new());
        Some(ParseJob {
            language: grammar.language.clone(),
            old_tree: self.tree.clone(),
            text: text.to_owned(),
            generation: self.generation,
        })
    }

    /// Installs a job's tree, replaying the edits made since it started.
    pub fn finish_job(&mut self, parsed: ParsedTree) {
        if parsed.generation != self.generation {
            return;
        }
        let edits = self.job_edits.take().unwrap_or_default();
        if let Some(mut tree) = parsed.tree {
            for edit in &edits {
                tree.edit(edit);
            }
            self.tree = Some(tree);
            self.stale = !edits.is_empty();
        }
    }

    /**
     * Highlighted spans overlapping `range`, sorted and non-overlapping:
     * where captures nest, the innermost wins; for the same node, the
     * first pattern of the query wins.
     */
    pub fn highlights(&mut self, text: &str, range: Range<usize>) -> Vec<Span> {
        if self.language == Language::Redis {
            return redis_highlights(text, range);
        }
        self.reparse(text);
        let Some(grammar) = self.grammar() else {
            return Vec::new();
        };
        let mut captures = Vec::new();
        let pieces = if self.language == Language::Sql {
            self.statements.pieces(text, &range, grammar)
        } else {
            None
        };
        if let Some(pieces) = pieces {
            for piece in pieces {
                let window = piece.range.start.max(range.start)..piece.range.end.min(range.end);
                if window.is_empty() {
                    continue;
                }
                match (&piece.tree, &self.tree) {
                    (Some(tree), _) => {
                        let start = piece.range.start;
                        let source = &text[piece.range.clone()];
                        let local = window.start - start..window.end - start;
                        capture(grammar, tree, source, local, start, &mut captures);
                    }
                    (None, Some(tree)) => capture(grammar, tree, text, window, 0, &mut captures),
                    (None, None) => {}
                }
            }
        } else if let Some(tree) = &self.tree {
            capture(grammar, tree, text, range.clone(), 0, &mut captures);
        }
        flatten(captures, &range)
    }

    /**
     * Multi-line nodes as foldable row ranges (one per start row, the
     * longest), or `None` without a syntax tree. A node ending at the
     * start of a line doesn't include that line.
     */
    pub fn fold_ranges(&mut self, text: &str) -> Option<Vec<(usize, usize)>> {
        let mut ends: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        self.multi_line_nodes(text, 0..text.len(), |start, end| {
            let entry = ends.entry(start).or_insert(end);
            *entry = (*entry).max(end);
        })?;
        Some(ends.into_iter().collect())
    }

    /**
     * Start rows of the multi-line nodes starting in `rows`, visiting
     * only nodes that overlap those rows' bytes (cheap enough per paint).
     * `None` without a syntax tree.
     */
    pub fn fold_starts_in(
        &mut self,
        text: &str,
        rows: Range<usize>,
        bytes: Range<usize>,
    ) -> Option<std::collections::HashSet<usize>> {
        let mut starts = std::collections::HashSet::new();
        self.multi_line_nodes(text, bytes, |start, _| {
            if rows.contains(&start) {
                starts.insert(start);
            }
        })?;
        Some(starts)
    }

    /**
     * Calls `f(start_row, end_row)` for the named multi-line nodes that
     * overlap `bytes`, from the statements' own trees where SQL has them
     * (see [`StatementTrees`]). `None` without a syntax tree.
     */
    fn multi_line_nodes(
        &mut self,
        text: &str,
        bytes: Range<usize>,
        mut f: impl FnMut(usize, usize),
    ) -> Option<()> {
        self.reparse(text);
        let pieces = match (self.language, self.grammar()) {
            (Language::Sql, Some(grammar)) => self.statements.pieces(text, &bytes, grammar),
            _ => None,
        };
        let Some(pieces) = pieces else {
            walk_multi_line(self.tree.as_ref()?, bytes, 0, f);
            return Some(());
        };
        for piece in pieces {
            if piece.range.start > bytes.end || bytes.start > piece.range.end {
                continue;
            }
            match (&piece.tree, &self.tree) {
                (Some(tree), _) => {
                    let start = piece.range.start;
                    let local =
                        bytes.start.saturating_sub(start)..bytes.end.min(piece.range.end) - start;
                    walk_multi_line(tree, local, piece.start_row, &mut f);
                }
                /*
                 * The whole text's nodes run on into the next statement:
                 * cut them at this one's end.
                 */
                (None, Some(tree)) => walk_multi_line(tree, bytes.clone(), 0, |start, end| {
                    let end = end.min(piece.last_row);
                    if piece.start_row <= start && start < end {
                        f(start, end);
                    }
                }),
                (None, None) => {}
            }
        }
        Some(())
    }

    /// The smallest node strictly larger than `range` that contains it.
    pub fn expand(&mut self, text: &str, range: Range<usize>) -> Option<Range<usize>> {
        self.reparse(text);
        let tree = self.tree.as_ref()?;
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(range.start, range.end)?;
        loop {
            let r = node.byte_range();
            if r.start <= range.start && range.end <= r.end && r != range {
                return Some(r);
            }
            node = node.parent()?;
        }
    }

    /**
     * The smallest `kind` node around `range`, as (whole node, its body
     * without the braces or the header).
     */
    pub fn enclosing(
        &mut self,
        text: &str,
        range: Range<usize>,
        kind: NodeKind,
    ) -> Option<(Range<usize>, Range<usize>)> {
        self.reparse(text);
        let tree = self.tree.as_ref()?;
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(range.start, range.end)?;
        loop {
            if node_is(node, kind) && node.byte_range().start <= range.start {
                let outer = node.byte_range();
                let inner = body(node, text).unwrap_or_else(|| outer.clone());
                return Some((outer, inner));
            }
            node = node.parent()?;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextNode {
    pub kind: String,
    /// The node's field in its parent (`name`, `table`, `body`, ...).
    pub field: Option<String>,
    pub named: bool,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Context {
    pub token: Option<ContextNode>,
    pub previous: Option<ContextNode>,
    /// Innermost first, the root last.
    pub ancestors: Vec<ContextNode>,
}

impl Syntax {
    /**
     * The syntax around `offset`: the leaf token it is in or right after
     * (`None` after whitespace), the leaf before that, and the nodes
     * containing it, innermost first. `None` without a syntax tree.
     */
    pub fn context(&mut self, text: &str, offset: usize) -> Option<Context> {
        self.reparse(text);
        let pieces = match (self.language, self.grammar()) {
            (Language::Sql, Some(grammar)) => {
                self.statements.pieces(text, &(offset..offset), grammar)
            }
            _ => None,
        };
        /*
         * The statement the offset is in or right after; its own tree
         * doesn't run on into the next statement.
         */
        let piece = pieces.and_then(|pieces| {
            pieces
                .iter()
                .rev()
                .find(|piece| piece.range.start < offset)
                .or(pieces.first())
        });
        if let Some(piece) = piece
            && let Some(tree) = &piece.tree
        {
            let start = piece.range.start;
            return Some(context_in(tree, offset - start, start));
        }
        Some(context_in(self.tree.as_ref()?, offset, 0))
    }
}

/// [`Syntax::context`] in `tree`, its ranges shifted by `shift`.
fn context_in(tree: &Tree, offset: usize, shift: usize) -> Context {
    let root = tree.root_node();
    // Descend into the last child the offset is in or right after.
    let mut path = vec![(root, None)];
    let mut node = root;
    while let Some((child, field)) =
        last_child(node, |c| c.start_byte() < offset && offset <= c.end_byte())
    {
        path.push((child, field));
        node = child;
    }
    let token = (path.len() > 1 && node.child_count() == 0).then_some(node);
    let boundary = token.map_or(offset, |t| t.start_byte());
    // The last leaf ending at or before the boundary.
    let mut previous = None;
    let mut node = root;
    while let Some((child, field)) = last_child(node, |c| c.start_byte() < boundary) {
        previous = Some((child, field));
        node = child;
    }
    let previous = previous.filter(|(n, _)| n.child_count() == 0);
    let shifted = |n, f| context_node(n, f, shift);
    Context {
        token: token.map(|t| shifted(t, path.last().and_then(|(_, f)| f.clone()))),
        previous: previous.map(|(n, f)| shifted(n, f)),
        ancestors: path.into_iter().rev().map(|(n, f)| shifted(n, f)).collect(),
    }
}

/// The last non-empty child of `node` matching `pred`, with its field name.
fn last_child(node: Node, pred: impl Fn(Node) -> bool) -> Option<(Node, Option<String>)> {
    (0..node.child_count()).rev().find_map(|ix| {
        let child = node.child(ix)?;
        (child.start_byte() < child.end_byte() && pred(child))
            .then(|| (child, node.field_name_for_child(ix).map(str::to_owned)))
    })
}

fn context_node(node: Node, field: Option<String>, shift: usize) -> ContextNode {
    ContextNode {
        kind: node.kind().to_owned(),
        field,
        named: node.is_named(),
        range: node.start_byte() + shift..node.end_byte() + shift,
    }
}

fn node_is(node: Node, kind: NodeKind) -> bool {
    let name = node.kind();
    match kind {
        NodeKind::Function => {
            [
                "function",
                "method",
                "closure",
                "lambda",
                "arrow_function",
                "func_literal",
            ]
            .iter()
            .any(|part| name.contains(part))
                && !name.contains("call")
                && !name.contains("type")
                && !name.contains("signature")
                && node.named_child_count() > 0
                && node.child_by_field_name("body").is_some()
        }
        NodeKind::Class => [
            "class_declaration",
            "class_definition",
            "class_specifier",
            "struct_item",
            "struct_specifier",
            "enum_item",
            "impl_item",
            "trait_item",
            "interface_declaration",
            "type_declaration",
            "class",
        ]
        .contains(&name),
    }
}

/**
 * The inside of a node's `body` field: between its braces when it has
 * them, trimmed to whole lines when the braces sit on their own lines.
 */
fn body(node: Node, text: &str) -> Option<Range<usize>> {
    let body = node.child_by_field_name("body")?;
    let mut range = body.byte_range();
    let bytes = text.as_bytes();
    if range.len() >= 2
        && matches!(bytes[range.start], b'{' | b'(' | b'[')
        && matches!(bytes[range.end - 1], b'}' | b')' | b']')
    {
        range = range.start + 1..range.end - 1;
    }
    Some(super::text::trim_block(text, range))
}

/**
 * Paints `top` spans over `base` (both sorted and non-overlapping among
 * themselves, except that a later `top` span wins over an earlier one).
 */
pub(crate) fn overlay<'a>(base: Vec<Span>, top: impl IntoIterator<Item = &'a Span>) -> Vec<Span> {
    let mut spans = base;
    for over in top {
        let range = &over.range;
        let mut cut = Vec::with_capacity(spans.len() + 2);
        for span in spans {
            if span.range.end <= range.start || span.range.start >= range.end {
                cut.push(span);
                continue;
            }
            if span.range.start < range.start {
                cut.push(Span {
                    range: span.range.start..range.start,
                    highlight: span.highlight,
                });
            }
            if span.range.end > range.end {
                cut.push(Span {
                    range: range.end..span.range.end,
                    highlight: span.highlight,
                });
            }
        }
        let at = cut.partition_point(|span| span.range.start < range.start);
        cut.insert(at, over.clone());
        spans = cut;
    }
    spans
}

/**
 * Calls `f(start_row, end_row)` for the named multi-line nodes of `tree`
 * overlapping `bytes`, rows shifted by `row_offset`. A node ending at the
 * start of a line doesn't include that line.
 */
fn walk_multi_line(
    tree: &Tree,
    bytes: Range<usize>,
    row_offset: usize,
    mut f: impl FnMut(usize, usize),
) {
    let mut cursor = tree.walk();
    let mut descend = true;
    loop {
        let moved = if descend && cursor.goto_first_child() {
            true
        } else {
            loop {
                if cursor.goto_next_sibling() {
                    break true;
                }
                if !cursor.goto_parent() {
                    break false;
                }
            }
        };
        if !moved {
            break;
        }
        let node = cursor.node();
        let range = node.byte_range();
        if range.end < bytes.start {
            descend = false;
            continue;
        }
        if range.start > bytes.end {
            /*
             * Later siblings are further on: skip them, back to the
             * parent (whose next sibling the loop visits next).
             */
            if !cursor.goto_parent() {
                break;
            }
            descend = false;
            continue;
        }
        let (start, end) = (node.start_position(), node.end_position());
        let end_row = if end.column == 0 {
            end.row.saturating_sub(1)
        } else {
            end.row
        };
        if node.is_named() && end_row > start.row {
            f(start.row + row_offset, end_row + row_offset);
        }
        // A single-line node has no multi-line children.
        descend = end_row > start.row;
    }
}

/**
 * Collects the captures of `tree` (parsed from `source`) in `window`, as
 * ranges shifted by `offset` into the editor's text.
 */
fn capture(
    grammar: &Grammar,
    tree: &Tree,
    source: &str,
    window: Range<usize>,
    offset: usize,
    captures: &mut Vec<(Range<usize>, Option<Highlight>, usize)>,
) {
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(window);
    let mut matches = cursor.captures(&grammar.query, tree.root_node(), source.as_bytes());
    while let Some((m, ix)) = matches.next() {
        let capture = m.captures()[*ix];
        let range = capture.node.start_byte() + offset..capture.node.end_byte() + offset;
        /*
         * A plain capture (`@variable`) still claims its node so a later,
         * more generic pattern can't color it.
         */
        let highlight = grammar.highlights[capture.index as usize];
        captures.push((range, highlight, m.pattern_index));
    }
}

/// Resolves overlapping captures into flat spans clipped to `window`.
fn flatten(
    mut captures: Vec<(Range<usize>, Option<Highlight>, usize)>,
    window: &Range<usize>,
) -> Vec<Span> {
    // Outer (earlier start, longer) first; same node: earlier pattern first.
    captures.sort_by(|a, b| {
        a.0.start
            .cmp(&b.0.start)
            .then(b.0.end.cmp(&a.0.end))
            .then(a.2.cmp(&b.2))
    });
    captures.dedup_by(|b, a| a.0 == b.0);

    // Sweep with a stack of open captures; the top one colors the text.
    let mut spans: Vec<Span> = Vec::new();
    let mut stack: Vec<(usize, Option<Highlight>)> = Vec::new();
    let mut pos = window.start;
    let emit = |spans: &mut Vec<Span>, from: usize, to: usize, top: Option<Highlight>| {
        let (from, to) = (from.max(window.start), to.min(window.end));
        if from >= to {
            return;
        }
        if let Some(highlight) = top {
            match spans.last_mut() {
                Some(last) if last.range.end == from && last.highlight == highlight => {
                    last.range.end = to;
                }
                _ => spans.push(Span {
                    range: from..to,
                    highlight,
                }),
            }
        }
    };
    for (range, highlight, _) in captures {
        while let Some(&(end, top)) = stack.last() {
            if end > range.start {
                break;
            }
            emit(&mut spans, pos, end, top);
            pos = pos.max(end);
            stack.pop();
        }
        let top = stack.last().and_then(|&(_, top)| top);
        emit(&mut spans, pos, range.start, top);
        pos = pos.max(range.start);
        stack.push((range.end, highlight));
    }
    while let Some((end, top)) = stack.pop() {
        emit(&mut spans, pos, end, top);
        pos = pos.max(end);
    }
    spans
}

/// Redis option words, highlighted when they follow the command.
const REDIS_OPTIONS: &[&str] = &[
    "EX",
    "PX",
    "EXAT",
    "PXAT",
    "NX",
    "XX",
    "GT",
    "LT",
    "KEEPTTL",
    "GET",
    "CH",
    "INCR",
    "WITHSCORES",
    "LIMIT",
    "MATCH",
    "COUNT",
    "TYPE",
    "BY",
    "ASC",
    "DESC",
    "ALPHA",
    "STORE",
    "WEIGHTS",
    "AGGREGATE",
    "SUM",
    "MIN",
    "MAX",
    "REV",
    "BYSCORE",
    "BYLEX",
    "MAXLEN",
    "MINID",
    "BLOCK",
    "STREAMS",
    "GROUP",
    "NOACK",
    "IDLE",
    "RETRYCOUNT",
    "FORCE",
    "JUSTID",
    "LEFT",
    "RIGHT",
    "BEFORE",
    "AFTER",
    "WITHVALUES",
    "FIELDS",
    "FNX",
    "FXX",
    "PERSIST",
    "REPLACE",
    "ABSTTL",
    "FREQ",
    "DB",
    "COPY",
    "AUTH",
    "AUTH2",
    "KEYS",
    "RANK",
    "WITHCODE",
];

/**
 * A line-based tokenizer for Redis command scripts: the first word of a
 * line is the command, then options, numbers, quoted strings and `#`
 * comments.
 */
fn redis_highlights(text: &str, window: Range<usize>) -> Vec<Span> {
    let start = text[..window.start].rfind('\n').map_or(0, |ix| ix + 1);
    let end = text[window.end..]
        .find('\n')
        .map_or(text.len(), |ix| window.end + ix);
    let mut spans = Vec::new();
    let mut line_start = start;
    for line in text[start..end].split('\n') {
        redis_line(line, line_start, &mut spans);
        line_start += line.len() + 1;
    }
    spans.retain(|span: &Span| span.range.end > window.start && span.range.start < window.end);
    spans
}

fn redis_line(line: &str, base: usize, spans: &mut Vec<Span>) {
    let bytes = line.as_bytes();
    let mut ix = 0;
    let mut word_ix = 0;
    let mut push = |range: Range<usize>, highlight| {
        spans.push(Span {
            range: base + range.start..base + range.end,
            highlight,
        });
    };
    while ix < bytes.len() {
        let c = bytes[ix];
        if c.is_ascii_whitespace() {
            ix += 1;
            continue;
        }
        if c == b'#' && word_ix == 0 {
            push(ix..bytes.len(), Highlight::Comment);
            return;
        }
        let start = ix;
        if c == b'"' || c == b'\'' {
            ix += 1;
            while ix < bytes.len() && bytes[ix] != c {
                ix += if bytes[ix] == b'\\' { 2 } else { 1 };
            }
            ix = (ix + 1).min(bytes.len());
            push(start..ix, Highlight::String);
        } else {
            while ix < bytes.len() && !bytes[ix].is_ascii_whitespace() {
                ix += 1;
            }
            let word = &line[start..ix];
            let highlight = if word_ix == 0 {
                Some(Highlight::Keyword)
            } else if word.parse::<f64>().is_ok() || matches!(word, "+inf" | "-inf") {
                Some(Highlight::Number)
            } else if REDIS_OPTIONS.contains(&word.to_ascii_uppercase().as_str()) {
                Some(Highlight::Attribute)
            } else if word_ix == 1 {
                Some(Highlight::Property)
            } else {
                None
            };
            if let Some(highlight) = highlight {
                push(start..ix, highlight);
            }
        }
        word_ix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(lang: Language, text: &str) -> Vec<(String, Highlight)> {
        let mut syntax = Syntax::new(lang, text);
        syntax
            .highlights(text, 0..text.len())
            .into_iter()
            .map(|span| (text[span.range].to_string(), span.highlight))
            .collect()
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn slow_reparses_go_to_a_job() {
        use crate::components::editor::buffer::Buffer;
        let text = "fn f(x: usize) -> usize {\n    x + 1\n}\n".repeat(3_000);
        let mut buffer = Buffer::new(&text);
        let mut syntax = Syntax::new(Language::Rust, buffer.text());
        syntax.set_background(true);
        // Broken code near the start makes error recovery slow.
        let info = buffer.replace(0..0, "(((((((");
        syntax.edit(&info);
        syntax.highlights(buffer.text(), 0..100);
        let job = syntax.take_job(buffer.text()).expect("over budget");
        let info = buffer.replace(0..0, "x");
        syntax.edit(&info);
        syntax.finish_job(job.run());
        let tree = syntax.tree.as_ref().expect("installed");
        assert_eq!(tree.root_node().end_byte(), buffer.len());
        assert!(syntax.stale, "the replayed edit still needs a reparse");
        assert!(!syntax.highlights(buffer.text(), 0..200).is_empty());
    }

    #[test]
    fn nested_captures_flatten_innermost_first() {
        use Highlight::{Escape, String};
        let spans = flatten(
            vec![(0..10, Some(String), 0), (3..5, Some(Escape), 1)],
            &(0..10),
        );
        let ranges: Vec<_> = spans
            .iter()
            .map(|s| (s.range.clone(), s.highlight))
            .collect();
        assert_eq!(
            ranges,
            vec![(0..3, String), (3..5, Escape), (5..10, String)]
        );
    }

    #[test]
    fn overlay_cuts_what_it_covers() {
        use Highlight::{Dimmed, Keyword, String, Type};
        let span = |range: Range<usize>, highlight| Span { range, highlight };
        let base = vec![span(0..4, Keyword), span(5..12, String)];
        let top = [span(2..7, Type), span(10..11, Dimmed)];
        let got: Vec<_> = overlay(base, &top)
            .into_iter()
            .map(|s| (s.range, s.highlight))
            .collect();
        assert_eq!(
            got,
            vec![
                (0..2, Keyword),
                (2..7, Type),
                (7..10, String),
                (10..11, Dimmed),
                (11..12, String),
            ]
        );
    }

    #[test]
    fn redis_commands() {
        let got = spans(Language::Redis, "SET user:1 \"Ada\" EX 60\n# note");
        assert_eq!(
            got,
            vec![
                ("SET".into(), Highlight::Keyword),
                ("user:1".into(), Highlight::Property),
                ("\"Ada\"".into(), Highlight::String),
                ("EX".into(), Highlight::Attribute),
                ("60".into(), Highlight::Number),
                ("# note".into(), Highlight::Comment),
            ]
        );
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_highlights_and_reparses_after_an_edit() {
        let text = "fn main() { let x = 1; }";
        let mut syntax = Syntax::new(Language::Rust, text);
        let got = syntax.highlights(text, 0..text.len());
        assert!(
            got.iter()
                .any(|s| &text[s.range.clone()] == "fn" && s.highlight == Highlight::Keyword)
        );
        assert!(
            got.iter()
                .any(|s| &text[s.range.clone()] == "main" && s.highlight == Highlight::Function)
        );

        let mut buffer = super::super::buffer::Buffer::new(text);
        let info = buffer.replace(20..21, "\"s\"");
        syntax.edit(&info);
        let text = buffer.text();
        let got = syntax.highlights(text, 0..text.len());
        assert!(
            got.iter()
                .any(|s| &text[s.range.clone()] == "\"s\"" && s.highlight == Highlight::String)
        );
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn postgres_keywords() {
        let got = spans(Language::Sql, "SELECT id FROM users WHERE id = 1;");
        assert!(got.contains(&("SELECT".into(), Highlight::Keyword)));
        assert!(got.contains(&("1".into(), Highlight::Number)));
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn statements_a_blank_line_ends_keep_their_colors() {
        let text = "SELECT * FROM a;\nSELECT * FROM b\n\n-- next\nSELECT * FROM bookmarks";
        let got = spans(Language::Sql, text);
        let keywords = got
            .iter()
            .filter(|(t, h)| t == "SELECT" && *h == Highlight::Keyword);
        assert_eq!(keywords.count(), 3);
        assert!(got.contains(&("bookmarks".into(), Highlight::Type)));
        assert!(got.contains(&(";".into(), Highlight::Punctuation)));
        assert!(got.contains(&("-- next".into(), Highlight::Comment)));
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn statements_a_blank_line_ends_fold_on_their_own() {
        let text = "SELECT * FROM a\n\nSELECT *\nFROM b\nWHERE x = 1\n";
        let mut syntax = Syntax::new(Language::Sql, text);
        assert_eq!(syntax.fold_ranges(text), Some(vec![(2, 4), (3, 4)]));
        let starts = syntax.fold_starts_in(text, 0..5, 0..text.len()).unwrap();
        assert_eq!(starts, [2, 3].into_iter().collect());
        let second = text.find("\nSELECT").unwrap() + 1;
        let starts = syntax
            .fold_starts_in(text, 2..3, second..second + 8)
            .unwrap();
        assert_eq!(starts, [2].into_iter().collect());
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn context_in_a_statement_after_a_blank_line() {
        let kinds = |c: &Option<ContextNode>| c.as_ref().map(|n| n.kind.clone());
        let text = "SELECT * FROM a\n\nSELECT * FROM us";
        let mut syntax = Syntax::new(Language::Sql, text);
        let context = syntax.context(text, text.len()).unwrap();
        let token = context.token.as_ref().unwrap();
        assert_eq!(&text[token.range.clone()], "us");
        assert_eq!(kinds(&context.previous).as_deref(), Some("keyword_from"));
        assert!(context.ancestors.iter().any(|n| n.kind == "relation"));
        assert!(context.ancestors.iter().all(|n| n.kind != "ERROR"));
        let end = text.find('\n').unwrap();
        let context = syntax.context(text, end).unwrap();
        assert_eq!(context.token.map(|t| &text[t.range]), Some("a"));
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn statement_trees_follow_edits() {
        use crate::components::editor::buffer::Buffer;
        let mut buffer = Buffer::new("SELECT 1\n\nSELECT * FROM t");
        let mut syntax = Syntax::new(Language::Sql, buffer.text());
        let at = buffer.len();
        let info = buffer.replace(at..at, "\n\nSELECT * FROM u");
        syntax.edit(&info);
        let text = buffer.text();
        let got: Vec<_> = syntax
            .highlights(text, 0..text.len())
            .into_iter()
            .map(|span| (text[span.range].to_string(), span.highlight))
            .collect();
        assert!(got.contains(&("t".into(), Highlight::Type)));
        assert!(got.contains(&("u".into(), Highlight::Type)));
        let start = text.rfind("SELECT").unwrap();
        let tail = syntax.highlights(text, start..text.len());
        assert!(tail.iter().all(|span| span.range.start >= start));
        assert_eq!(
            tail.first().map(|span| &text[span.range.clone()]),
            Some("SELECT")
        );
    }

    #[cfg(feature = "lang-mongo")]
    #[test]
    fn mongo_operators() {
        let got = spans(Language::Mongo, "db.users.find({ age: { $gt: 30 } })");
        assert!(got.contains(&("db".into(), Highlight::Keyword)));
        assert!(got.contains(&("$gt".into(), Highlight::Keyword)));
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn fold_ranges_follow_blocks() {
        let text = "fn a() {\n    if x {\n        y();\n    }\n}\nfn b() {}\n";
        let mut syntax = Syntax::new(Language::Rust, text);
        assert_eq!(syntax.fold_ranges(text), Some(vec![(0, 4), (1, 3)]));
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn fold_starts_only_in_the_given_rows() {
        let text = "fn a() {\n    x();\n}\nfn b() {\n    if y {\n        z();\n    }\n}\n";
        let mut syntax = Syntax::new(Language::Rust, text);
        let all = syntax.fold_starts_in(text, 0..9, 0..text.len()).unwrap();
        assert_eq!(all, [0, 3, 4].into_iter().collect());
        let start = text.find("fn b").unwrap();
        let some = syntax
            .fold_starts_in(text, 3..5, start..start + 20)
            .unwrap();
        assert_eq!(some, [3, 4].into_iter().collect());
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn enclosing_function() {
        let text = "fn a() {\n    let x = 1;\n}\n";
        let mut syntax = Syntax::new(Language::Rust, text);
        let (outer, inner) = syntax.enclosing(text, 15..15, NodeKind::Function).unwrap();
        assert_eq!(&text[outer], "fn a() {\n    let x = 1;\n}");
        assert_eq!(&text[inner], "    let x = 1;\n");
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn context_after_a_keyword_and_a_dot() {
        let kinds = |c: &Option<ContextNode>| c.as_ref().map(|n| n.kind.clone());
        let text = "SELECT id FROM us";
        let mut syntax = Syntax::new(Language::Sql, text);
        let context = syntax.context(text, text.len()).unwrap();
        assert_eq!(kinds(&context.token).as_deref(), Some("identifier"));
        assert_eq!(kinds(&context.previous).as_deref(), Some("keyword_from"));
        assert!(context.ancestors.iter().any(|n| n.kind == "relation"));
        assert_eq!(context.ancestors.last().unwrap().kind, "program");

        let text = "SELECT id FROM ";
        let mut syntax = Syntax::new(Language::Sql, text);
        let context = syntax.context(text, text.len()).unwrap();
        assert_eq!(context.token, None);
        assert_eq!(kinds(&context.previous).as_deref(), Some("keyword_from"));

        let text = "SELECT users.na FROM users";
        let mut syntax = Syntax::new(Language::Sql, text);
        let context = syntax.context(text, 15).unwrap();
        assert_eq!(context.token.as_ref().unwrap().range, 13..15);
        assert_eq!(kinds(&context.previous).as_deref(), Some("."));
        let field = context
            .ancestors
            .iter()
            .find(|n| n.kind == "field")
            .unwrap();
        assert_eq!(&text[field.range.clone()], "users.na");
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn context_names_fields() {
        let text = "fn main() { foo.ba }";
        let mut syntax = Syntax::new(Language::Rust, text);
        let context = syntax.context(text, 18).unwrap();
        let token = context.token.unwrap();
        assert_eq!(
            (token.kind.as_str(), token.field.as_deref()),
            ("field_identifier", Some("field"))
        );
        assert!(token.named);
        assert!(
            Syntax::new(Language::PlainText, "x")
                .context("x", 1)
                .is_none()
        );
    }
}
