//! Engine tests: text with `|` at the cursor, keys in Vim notation.

use super::*;
use crate::components::editor::language::Language;

#[derive(Default)]
struct FakeHost {
    clipboard: Option<String>,
    events: Vec<VimEvent>,
    top: usize,
    diagnostics: Vec<usize>,
    wrap: bool,
}

impl Host for FakeHost {
    fn clipboard_read(&mut self) -> Option<String> {
        self.clipboard.clone()
    }
    fn clipboard_write(&mut self, text: String) {
        self.clipboard = Some(text);
    }
    fn viewport(&self) -> (usize, usize) {
        (self.top, 10)
    }
    fn scroll(&mut self, scroll: Scroll) {
        if let Scroll::Rows(rows) = scroll {
            self.top = self.top.saturating_add_signed(rows);
        }
    }
    fn event(&mut self, event: VimEvent) {
        self.events.push(event);
    }
    fn wraps(&self) -> bool {
        self.wrap
    }
    fn display_move(&mut self, doc: &Doc, from: usize, delta: isize) -> Option<usize> {
        if self.wrap {
            // Pretend each display line is 2 chars wide.
            return Some(from.saturating_add_signed(delta * 2).min(doc.buffer.len()));
        }
        let row = doc.buffer.row(from).checked_add_signed(delta)?;
        (row <= doc.buffer.last_row()).then(|| doc.buffer.line_start(row))
    }
    fn diagnostic(&self, from: usize, forward: bool) -> Option<usize> {
        let starts = &self.diagnostics;
        if forward {
            starts.iter().copied().find(|&at| at > from)
        } else {
            starts.iter().copied().rev().find(|&at| at < from)
        }
    }
}

struct Session {
    vim: Vim,
    doc: Doc,
    host: FakeHost,
}

impl Session {
    fn new(marked: &str) -> Self {
        Self::with_language(marked, Language::PlainText)
    }

    fn with_language(marked: &str, language: Language) -> Self {
        let caret = marked.find('|').expect("caret marker");
        let mut doc = Doc::new(&marked.replacen('|', "", 1), language);
        doc.set_cursor(caret);
        Self {
            vim: Vim::default(),
            doc,
            host: FakeHost::default(),
        }
    }

    /// Every `|` is a cursor; the first is the primary.
    fn multi(marked: &str) -> Self {
        let mut carets = Vec::new();
        let mut text = String::new();
        for (ix, piece) in marked.split('|').enumerate() {
            if ix > 0 {
                carets.push(text.len());
            }
            text.push_str(piece);
        }
        let mut doc = Doc::new(&text, Language::PlainText);
        doc.set_cursor(carets[0]);
        doc.others = carets[1..].iter().map(|&at| Selection::caret(at)).collect();
        Self {
            vim: Vim::default(),
            doc,
            host: FakeHost::default(),
        }
    }

    fn show_all(&self) -> String {
        let mut heads: Vec<usize> = std::iter::once(self.doc.head())
            .chain(self.doc.others.iter().map(|sel| sel.head))
            .collect();
        heads.sort_unstable();
        let mut text = self.doc.text().to_owned();
        for head in heads.into_iter().rev() {
            text.insert(head, '|');
        }
        text
    }

    fn keys(&mut self, keys: &str) -> &mut Self {
        for key in Key::parse(keys) {
            self.vim
                .feed(Input::Key(key), &mut self.doc, &mut self.host);
        }
        self
    }

    fn text(&mut self, text: &str) -> &mut Self {
        self.vim
            .feed(Input::Text(text.into()), &mut self.doc, &mut self.host);
        self
    }

    fn show(&self) -> String {
        let mut text = self.doc.text().to_owned();
        text.insert(self.doc.head(), '|');
        text
    }
}

fn run(start: &str, keys: &str) -> String {
    Session::new(start).keys(keys).show()
}

#[test]
fn motions() {
    assert_eq!(run("|foo bar baz", "w"), "foo |bar baz");
    assert_eq!(run("|foo bar baz", "2w"), "foo bar |baz");
    assert_eq!(run("|foo bar baz", "$"), "foo bar ba|z");
    assert_eq!(run("foo bar ba|z", "0"), "|foo bar baz");
    assert_eq!(run("  |foo", "0^"), "  |foo");
    assert_eq!(run("|a\nb\nc", "G"), "a\nb\n|c");
    assert_eq!(run("a\nb\n|c", "gg"), "|a\nb\nc");
    assert_eq!(run("|a\nb\nc", "2G"), "a\n|b\nc");
    assert_eq!(run("|a,b,c", "f,;"), "a,b|,c");
    assert_eq!(run("|a,b,c", "t,;"), "a,|b,c");
    assert_eq!(run("|f(a[1])", "%"), "f(a[1]|)");
    assert_eq!(run("|abc", "l$h"), "a|bc");
}

#[test]
fn vertical_moves_keep_the_column() {
    assert_eq!(run("abc|d\nx\nabcdef", "jj"), "abcd\nx\nabc|def");
    assert_eq!(run("a|b\nabcdef", "$j"), "ab\nabcde|f");
}

#[test]
fn delete_change_yank() {
    assert_eq!(run("foo |bar baz", "dw"), "foo |baz");
    assert_eq!(
        run("foo |bar\nbaz", "dw"),
        "foo| \nbaz",
        "dw stops at the line end"
    );
    assert_eq!(run("|a\nb\nc", "dd"), "|b\nc");
    assert_eq!(run("a\nb\n|c", "dd"), "a\n|b");
    assert_eq!(run("|a\nb\nc", "2dd"), "|c");
    assert_eq!(run("|a\nb\nc", "dj"), "|c");
    assert_eq!(run("foo |bar baz", "cwqux<Esc>"), "foo qu|x baz");
    assert_eq!(run("foo |bar baz", "ciwX<Esc>"), "foo |X baz");
    assert_eq!(run("say(|hello, world)", "ci(x<Esc>"), "say(|x)");
    assert_eq!(run("say \"hi |there\" now", "di\""), "say \"|\" now");
    assert_eq!(run("say \"hi |there\" now", "da\""), "say |now");
    assert_eq!(run("|abc", "x"), "|bc");
    assert_eq!(run("ab|c", "X"), "a|c");
    assert_eq!(run("a|bc", "D"), "|a");
    assert_eq!(run("a|bc", "Cx<Esc>"), "a|x");
    assert_eq!(run("  |a\nb", "ccx<Esc>"), "  |x\nb", "cc keeps the indent");
    assert_eq!(run("|a b", "yiwP"), "|aa b");
    assert_eq!(run("|a\nb", "yyp"), "a\n|a\nb");
    assert_eq!(run("|a\nb", "yyjp"), "a\nb\n|a");
    assert_eq!(run("|ab", "xp"), "b|a");
    assert_eq!(run("|one two", "dwwP"), "twone| o");
}

#[test]
fn text_objects() {
    assert_eq!(run("fn f() {\n    |a;\n    b;\n}", "di{"), "fn f() {\n|}");
    assert_eq!(run("x = [1, |2]", "da["), "x =| ");
    assert_eq!(run("a\n|b\n\nc", "dap"), "|c");
    assert_eq!(run("|foo bar", "d2aw"), "|");
}

#[cfg(feature = "lang-rust")]
#[test]
fn syntax_text_objects() {
    let mut s = Session::with_language("fn a() {\n    |x();\n}\n\nfn b() {}\n", Language::Rust);
    s.keys("dif");
    assert_eq!(s.show(), "fn a() {\n|}\n\nfn b() {}\n");
    let mut s = Session::with_language("fn a() {\n    |x();\n}\nfn b() {}", Language::Rust);
    s.keys("daf");
    assert_eq!(s.show(), "|\nfn b() {}");
}

#[test]
fn counts_and_repeat() {
    assert_eq!(run("|a b c d", "dw."), "|c d");
    assert_eq!(run("|a b c d e", "dw2."), "|d e");
    assert_eq!(run("|x\nx\nx", "Ay<Esc>j.j."), "xy\nxy\nx|y");
    assert_eq!(run("|ab", "3ix<Esc>"), "xx|xab");
    assert_eq!(run("|a", "3ox<Esc>"), "a\nx\nx\n|x");
    assert_eq!(run("|foo\nbar", "ciwX<Esc>j0."), "X\n|X");
}

#[test]
fn undo_redo_groups_a_command_and_its_insert() {
    let mut s = Session::new("|foo bar");
    s.keys("cwX<Esc>");
    assert_eq!(s.show(), "|X bar");
    s.keys("u");
    assert_eq!(s.show(), "|foo bar");
    s.keys("<C-r>");
    assert_eq!(s.show(), "|X bar");
}

#[test]
fn insert_mode() {
    assert_eq!(run("|", "ifn f(<Esc>"), "fn f|()");
    assert_eq!(run("|", "i{<CR>x<Esc>"), "{\n    |x\n}");
    assert_eq!(run("a|b", "a<BS><Esc>"), "|a");
    assert_eq!(run("foo bar|", "a<C-w><Esc>"), "foo| ");
    assert_eq!(run("|", "ia<Esc>"), "|a");
    let mut s = Session::new("|");
    s.keys("i").text("héllo").keys("<Esc>");
    assert_eq!(s.show(), "héll|o");
}

#[test]
fn replace_mode_and_r() {
    assert_eq!(run("|abc", "Rxy<Esc>"), "x|yc");
    assert_eq!(run("|abc", "Rxyz!<BS><BS><Esc>"), "x|yc");
    assert_eq!(run("|abc", "2rx"), "x|xc");
    assert_eq!(run("|abc", "r<CR>"), "\n|bc");
}

#[test]
fn visual_modes() {
    assert_eq!(run("|foo bar", "vey"), "|foo bar");
    assert_eq!(run("|foo bar", "ved"), "| bar");
    assert_eq!(run("a\n|b\nc", "Vjd"), "|a");
    assert_eq!(run("|abc\ndef\nghi", "<C-v>jld"), "|c\nf\nghi");
    assert_eq!(run("|abc\ndef", "<C-v>jIX<Esc>"), "|Xabc\nXdef");
    assert_eq!(run("|ab\nabc", "<C-v>j$AX<Esc>"), "ab|X\nabcX");
    assert_eq!(run("|foo bar", "viwU"), "|FOO bar");
    assert_eq!(run("|a b", "vp"), "|a b", "empty register leaves the text");
    assert_eq!(run("|foo bar", "yiwwviwp"), "foo fo|o");
    assert_eq!(run("|a\nb\nc", "Vj>"), "    |a\n    b\nc");
    assert_eq!(run("|foo", "vlrx"), "|xxo");
}

#[test]
fn surround() {
    assert_eq!(run("|word", "ysiw)"), "|(word)");
    assert_eq!(run("|word", "ysiw("), "|( word )");
    assert_eq!(run("|word", "ysiw\""), "|\"word\"");
    assert_eq!(run("  |say hi  ", "yss]"), "  |[say hi]  ");
    assert_eq!(run("(|word)", "ds("), "|word");
    assert_eq!(run("( |word )", "ds("), "|word");
    assert_eq!(run("\"|word\"", "cs\"'"), "|'word'");
    assert_eq!(run("[|word]", "cs]{"), "|{ word }");
    assert_eq!(run("|foo bar", "veS)"), "|(foo) bar");
    assert_eq!(run("|word", "ysiw)l."), "(|(word))", "surround repeats");
}

#[test]
fn search_and_substitute() {
    assert_eq!(run("|a foo b foo", "/foo<CR>"), "a |foo b foo");
    assert_eq!(run("|a foo b foo", "/foo<CR>n"), "a foo b |foo");
    assert_eq!(run("|a foo b foo", "/foo<CR>nn"), "a |foo b foo");
    assert_eq!(run("a foo b |foo", "?foo<CR>"), "a |foo b foo");
    assert_eq!(run("|x foo x", "*"), "x foo |x");
    assert_eq!(run("|a\na\nb", ":%s/a/z/<CR>"), "z\n|z\nb");
    assert_eq!(run("|aa\naa", ":s/a/z/g<CR>"), "|zz\naa");
    assert_eq!(run("|a b", r":s/\(\w\) \(\w\)/\2 \1/<CR>"), "|b a");
    assert_eq!(run("|a\nb\nc", ":2<CR>"), "a\n|b\nc");
    assert_eq!(run("|c\nb\na", ":sort<CR>"), "|a\nb\nc");
    assert_eq!(run("|a\nb\nc", ":2,3d<CR>"), "|a");
    assert_eq!(run("|a\nb\nc", "Vj:s/$/;/<CR>"), "a;\n|b;\nc");
}

#[test]
fn registers() {
    assert_eq!(run("|a b", "\"ayiww\"ap"), "a b|a");
    assert_eq!(
        run("|a b", "\"ayiw\"Ayiww\"ap"),
        "a ba|a",
        "append register"
    );
    assert_eq!(run("|a\nb", "ddyy\"1p"), "b\n|a");
    let mut s = Session::new("|word");
    s.keys("\"+yiw");
    assert_eq!(s.host.clipboard.as_deref(), Some("word"));
    s.host.clipboard = Some("clip".into());
    s.keys("\"+P");
    assert_eq!(s.show(), "cli|pword");
}

#[test]
fn join_increment_case() {
    assert_eq!(run("|a\n  b", "J"), "a| b");
    assert_eq!(run("|a\n  b", "gJ"), "a|  b");
    assert_eq!(run("|x 41 y", "<C-a>"), "x 4|2 y");
    assert_eq!(run("|x -1 y", "3<C-a>"), "x |2 y");
    assert_eq!(run("|x 5", "10<C-x>"), "x -|5");
    assert_eq!(run("|ab", "~"), "A|b");
    assert_eq!(run("|ab cd", "gUiw"), "|AB cd");
    assert_eq!(run("|AB cd", "guu"), "|ab cd");
}

#[test]
fn comments() {
    let mut s = Session::with_language("|a\nb\nc", Language::Rust);
    s.keys("gcj");
    assert_eq!(s.show(), "|// a\n// b\nc");
    s.keys("gcc");
    assert_eq!(s.show(), "|a\n// b\nc");
}

#[test]
fn ex_write_quit_and_set() {
    let mut s = Session::new("|a");
    s.keys(":wq<CR>");
    assert_eq!(
        s.host.events,
        vec![VimEvent::Write, VimEvent::Quit { force: false }]
    );
    s.host.events.clear();
    s.keys(":set rnu ts=2<CR>");
    assert_eq!(s.host.events, vec![VimEvent::RelativeLineNumbers(true)]);
    assert_eq!(s.doc.tab_size, 2);
    s.keys(":bogus<CR>");
    assert_eq!(s.vim.message().map(|(_, error)| error), Some(true));
}

#[test]
fn modes_and_pending_keys() {
    let mut s = Session::new("|abc");
    s.keys("d");
    assert_eq!(s.vim.pending_keys(), "d");
    assert_eq!(s.vim.cursor_shape(), CursorShape::Underline);
    s.keys("<Esc>");
    assert_eq!(s.vim.pending_keys(), "");
    s.keys("v");
    assert_eq!(s.vim.mode(), VimMode::Visual);
    s.keys("<Esc>i");
    assert_eq!(s.vim.mode(), VimMode::Insert);
    assert_eq!(s.vim.cursor_shape(), CursorShape::Bar);
    s.keys("<Esc>:");
    assert_eq!(s.vim.cmdline(), Some((':', "")));
    s.keys("<BS>");
    assert_eq!(s.vim.cmdline(), None);
}

#[test]
fn marks_and_jumps() {
    assert_eq!(run("a\n|b\nc", "majj'a"), "a\n|b\nc");
    assert_eq!(run("a\nb|x\nc", "majj`a"), "a\nb|x\nc");
    assert_eq!(
        run("a\n|b\nc", "maggd'a"),
        "|c",
        "mark as an operator target"
    );
    assert_eq!(run("a\n|b", "maggOnew<Esc>'a"), "new\na\n|b");
    assert_eq!(run("|a\nb\nc", "G''"), "|a\nb\nc");
    assert_eq!(run("|a\nb\nc\nd", "G<C-o>"), "|a\nb\nc\nd");
    assert_eq!(run("|a\nb\nc\nd", "Ggg<C-o>"), "a\nb\nc\n|d");
    assert_eq!(run("|a\nb\nc\nd", "Ggg<C-o><Tab>"), "|a\nb\nc\nd");
}

#[test]
fn macros() {
    assert_eq!(run("|1 a\n1 b\n1 c", "qq<C-a>jq2@q"), "2 a\n2 b\n|2 c");
    assert_eq!(run("|x\nx\nx", "qwA!<Esc>jq@w@@"), "x!\nx!\nx|!");
    let mut s = Session::new("|a");
    s.keys("qaix<Esc>q");
    assert_eq!(
        s.vim.registers.get(Some('a'), &mut s.host).unwrap().text,
        "ix<Esc>"
    );
    assert_eq!(s.vim.recording_macro(), None);
    assert_eq!(run("|foo", "\"bywo<C-r>b<Esc>"), "foo\nfo|o");
}

#[test]
fn insert_ctrl_o_runs_one_command() {
    assert_eq!(run("|abc def", "A<C-o>0X<Esc>"), "|Xabc def");
    let mut s = Session::new("|ab");
    s.keys("i<C-o>");
    assert_eq!(s.vim.mode_label(), "(INSERT)");
    s.keys("l");
    assert_eq!(s.vim.mode(), VimMode::Insert);
}

#[test]
fn operator_with_search_target() {
    assert_eq!(run("|foo bar baz", "d/baz<CR>"), "|baz");
    assert_eq!(run("foo bar |baz", "d?bar<CR>"), "foo |baz");
    assert_eq!(run("|a x b x c", "d/x<CR>."), "|x c");
    assert_eq!(run("|foo bar", "d/bar<Esc>"), "|foo bar", "cancelled");
}

#[test]
fn reindent_and_format() {
    let mut s = Session::with_language("|fn a() {\nx();\n}", Language::Rust);
    s.keys("=G");
    assert_eq!(s.show(), "|fn a() {\n    x();\n}");
    let mut s = Session::new("|aaa bbb ccc ddd");
    s.keys(":set tw=8<CR>gqq");
    assert_eq!(s.show(), "aaa bbb\n|ccc ddd");
}

#[test]
fn tags() {
    assert_eq!(run("<a><b>|x</b></a>", "dit"), "<a><b>|</b></a>");
    assert_eq!(run("<a><b>|x</b></a>", "d2it"), "<a>|</a>");
    assert_eq!(run("|word", "ysiw<em>"), "|<em>word</em>");
    assert_eq!(
        run("|word", "ysiwtspan class=\"x\">"),
        "|<span class=\"x\">word</span>"
    );
    assert_eq!(run("<em>|word</em>", "dst"), "|word");
    assert_eq!(run("<em>|word</em>", "cst<b>"), "|<b>word</b>");
    assert_eq!(run("\"|word\"", "cs\"<i>"), "|<i>word</i>");
}

#[test]
fn global_normal_move_copy() {
    assert_eq!(run("|a1\nb\na2\nb", ":g/a/d<CR>"), "b\n|b");
    assert_eq!(run("|a1\nb\na2", ":v/a/d<CR>"), "a1\n|a2");
    assert_eq!(run("|x\ny", ":%norm A;<CR>"), "x;\ny|;");
    assert_eq!(run("|a\nb\nc", ":g/./normal I- <CR>"), "- a\n- b\n-| c");
    assert_eq!(run("|a\nb\nc", ":m $<CR>"), "b\nc\n|a");
    assert_eq!(run("a\nb\n|c", ":m 0<CR>"), "|c\na\nb");
    assert_eq!(run("|a\nb\nc", ":1,2m 3<CR>"), "c\na\n|b");
    assert_eq!(run("|a\nb", ":t .<CR>"), "a\n|a\nb");
    assert_eq!(run("|a\nb", ":t $<CR>"), "a\nb\n|a");
}

#[test]
fn repeat_substitute() {
    assert_eq!(run("|aa\naa", ":s/a/b/<CR>j&"), "ba\n|ba");
    assert_eq!(run("|aa\naa", ":s/a/b/g<CR>g&"), "bb\n|bb");
}

#[test]
fn folds() {
    let text = "|a {\n  b\n  c\n}\nd";
    let mut s = Session::new(text);
    s.keys("zfj");
    assert_eq!(s.doc.folds(), vec![(0, 1, true)]);
    s.keys("j");
    assert_eq!(s.show(), "a {\n  b\n|  c\n}\nd");
    s.keys("kzo");
    assert_eq!(s.doc.folds(), vec![(0, 1, false)]);
    s.keys("zczE");
    assert!(s.doc.folds().is_empty());
    let mut s = Session::new("|a\nb\nc\nd");
    s.keys("zfjdd");
    assert_eq!(s.show(), "|c\nd");
}

#[cfg(feature = "lang-rust")]
#[test]
fn syntax_folds() {
    let mut s = Session::with_language("fn a() {\n    |x();\n}\nfn b() {}", Language::Rust);
    s.keys("zc");
    assert_eq!(s.doc.folds(), vec![(0, 2, true)]);
    assert_eq!(
        s.show(),
        "|fn a() {\n    x();\n}\nfn b() {}",
        "cursor moves to the fold line"
    );
    s.keys("zR");
    assert_eq!(s.doc.folds(), vec![(0, 2, false)]);
}

#[test]
fn diagnostics_hover_definition() {
    let mut s = Session::new("|a b c d");
    s.host.diagnostics = vec![2, 6];
    s.keys("]d");
    assert_eq!(s.show(), "a |b c d");
    s.keys("]d[d");
    assert_eq!(s.show(), "a |b c d");
    s.keys("Kgdgrngra:set wrap<CR>");
    assert_eq!(
        s.host.events,
        vec![
            VimEvent::Hover,
            VimEvent::Definition,
            VimEvent::Rename,
            VimEvent::CodeActions,
            VimEvent::SoftWrap(true)
        ]
    );
}

#[test]
fn yank_reports_ranges_and_uses_the_clipboard() {
    let mut s = Session::new("|one two\nthree");
    s.keys("yiw");
    assert_eq!(s.vim.take_yanked(), vec![0..3]);
    assert!(s.vim.take_yanked().is_empty(), "taken once");
    assert_eq!(s.host.clipboard, None, "clipboard off by default");

    let mut s = Session::new("|one two\nthree");
    s.vim.set_clipboard(true);
    s.keys("yy");
    assert_eq!(s.host.clipboard.as_deref(), Some("one two\n"));
    s.host.clipboard = Some("X".into());
    s.keys("p");
    assert_eq!(s.show(), "o|Xne two\nthree");
    s.keys("uyyjp");
    assert_eq!(s.show(), "one two\nthree\n|one two");
}

#[test]
fn esc_clears_search_highlight() {
    let mut s = Session::new("|a foo foo");
    s.keys("/foo<CR>");
    assert!(s.vim.highlight_regex().is_some());
    s.keys("<Esc>");
    assert!(s.vim.highlight_regex().is_none());
    s.keys("n");
    assert!(s.vim.highlight_regex().is_some(), "n shows them again");
}

#[test]
fn j_k_follow_soft_wrap_without_a_count() {
    let mut s = Session::new("|abcdefgh\nx");
    s.host.wrap = true;
    s.keys("j");
    assert_eq!(s.show(), "ab|cdefgh\nx", "one display line down");
    s.keys("k");
    assert_eq!(s.show(), "|abcdefgh\nx");
    s.keys("1j");
    assert_eq!(s.show(), "abcdefgh\n|x", "a count moves by buffer line");
    let mut s = Session::new("|abcdefgh\nx\ny");
    s.host.wrap = true;
    s.keys("dj");
    assert_eq!(s.show(), "|y", "operators stay linewise");
}

fn multi(start: &str, keys: &str) -> String {
    Session::multi(start).keys(keys).show_all()
}

#[test]
fn multiple_cursors_run_each_command() {
    assert_eq!(multi("|foo bar\n|foo bar", "dw"), "|bar\n|bar");
    assert_eq!(multi("|foo bar\n|foo bar", "ciwx<Esc>"), "|x bar\n|x bar");
    assert_eq!(multi("|foo bar\n|foo bar", "vex"), "| bar\n| bar");
    assert_eq!(multi("|ab\n|ab", "x."), "|\n|");
    assert_eq!(multi("|ab\n|cd", "~"), "A|b\nC|d");
    assert_eq!(
        multi("ab|cd\n|x\nabcd\nabcd", "jj"),
        "abcd\nx\nab|cd\n|abcd"
    );
}

#[test]
fn multiple_cursors_insert() {
    assert_eq!(multi("|a\n|b", "ix<Esc>"), "|xa\n|xb");
    assert_eq!(multi("|a\n|b", "3ix<Esc>"), "xx|xa\nxx|xb");
    assert_eq!(multi("|a\n|b", "onew<Esc>"), "a\nne|w\nb\nne|w");
    assert_eq!(multi("a|b\nc|d", "a12<BS><Esc>"), "ab|1\ncd|1");
    assert_eq!(multi("|ab\n|cd", "Rxy<BS><Esc>"), "|xb\n|xd");
    let mut s = Session::multi("|a\n|b");
    s.keys("i").text("yz").keys("<Esc>");
    assert_eq!(s.show_all(), "y|za\ny|zb");
    s.keys("u");
    assert_eq!(s.doc.text(), "a\nb");
}

#[test]
fn multiple_cursors_merge_and_escape() {
    let mut s = Session::multi("|ab|c");
    s.keys("0");
    assert!(s.doc.others.is_empty());
    let mut s = Session::multi("|a\n|b");
    s.keys("<Esc>");
    assert!(s.doc.others.is_empty());
    let mut s = Session::multi("|ab\n|cd");
    s.keys("vl<Esc>");
    assert_eq!(s.show_all(), "a|b\nc|d");
    let mut s = Session::multi("|ab\n|cd");
    s.keys("<C-v>");
    assert!(s.doc.others.is_empty());
}

#[test]
fn gl_adds_a_cursor_on_the_next_match() {
    let mut s = Session::multi("|foo bar foo\nfoo");
    s.keys("gl");
    assert_eq!(s.show_all(), "|foo bar |foo\nfoo");
    assert_eq!(s.doc.head(), 8, "the new cursor is the primary");
    s.keys("glgl");
    assert_eq!(
        s.show_all(),
        "|foo bar |foo\n|foo",
        "wraps and skips taken matches"
    );
    s.keys("ciwx<Esc>");
    assert_eq!(s.doc.text(), "x bar x\nx");
    let mut s = Session::multi("foo |foo foo");
    s.keys("gL");
    assert_eq!(s.show_all(), "|foo |foo foo");
}

#[test]
fn multiple_cursors_paste_their_own_yank() {
    assert_eq!(multi("|ab\n|cd", "ylp"), "a|ab\nc|cd");
    assert_eq!(multi("|ab\n|cd", "xp"), "b|a\nd|c");
    let mut s = Session::multi("|ab\n|cd");
    s.keys("yl<Esc>jp");
    assert_eq!(s.doc.text(), "ab\ncad");
}

#[test]
fn mappings_replace_their_keys() {
    let mut s = Session::new("|one two three");
    s.keys(":nnoremap <leader>w dw<CR>").keys("<Space>w");
    assert_eq!(s.show(), "|two three");
    s.keys("2<Space>w");
    assert_eq!(s.show(), "|");

    let mut s = Session::new("|abc");
    s.keys(":nnoremap <leader>w dw<CR>").keys("<Space>l");
    assert_eq!(s.show(), "ab|c");

    let mut s = Session::new("|");
    s.keys(":inoremap jk <lt>Esc><CR>")
        .keys("i")
        .text("a")
        .text("j")
        .text("k");
    assert_eq!(s.vim.mode(), VimMode::Normal);
    assert_eq!(s.show(), "|a");
    s.keys("a").text("j").text("x");
    assert_eq!(s.show(), "ajx|");
}

#[test]
fn a_prefix_waits_until_the_timeout() {
    let mut s = Session::new("|abc");
    s.keys(":nnoremap <leader>x x<CR>").keys("<Space>");
    assert!(s.vim.map_waiting());
    assert_eq!(s.vim.pending_keys(), "␣");
    assert_eq!(s.show(), "|abc");
    s.vim.map_timeout(&mut s.doc, &mut s.host);
    assert!(!s.vim.map_waiting());
    assert_eq!(s.show(), "a|bc", "Space ran as itself");

    let mut s = Session::new("|abc");
    s.keys(":nnoremap Z x<CR>:nnoremap Zy X<CR>").keys("Z");
    assert_eq!(s.show(), "|abc");
    s.vim.map_timeout(&mut s.doc, &mut s.host);
    assert_eq!(s.show(), "|bc");
    s.keys(":nunmap Zy<CR>").keys("Z");
    assert_eq!(s.show(), "|c");
}

#[test]
fn recursive_mappings_remap_and_stop_on_loops() {
    let mut s = Session::new("|abcd");
    s.keys(":nnoremap Q x<CR>:nmap W QQ<CR>").keys("W");
    assert_eq!(s.show(), "|cd");
    s.keys(":nmap x xl<CR>").keys("x");
    assert_eq!(s.show(), "|d");
    s.keys(":nmap a b<CR>:nmap b a<CR>").keys("a");
    assert_eq!(
        s.vim.message().map(|(m, _)| m.to_owned()).as_deref(),
        Some("E223: Recursive mapping")
    );
    assert!(!s.vim.map_waiting());
}

#[test]
fn map_commands_list_unmap_and_clear() {
    let mut s = Session::new("|abc");
    s.keys(":nnoremap <leader>x x<CR>:nmap<Space><leader>x<CR>");
    assert_eq!(
        s.vim.message().map(|(m, _)| m.to_owned()).as_deref(),
        Some("n <Space>x * x")
    );
    s.keys(":nunmap <leader>x<CR>").keys("<Space>x");
    assert_eq!(s.show(), "a|c", "unmapped: Space moves, x deletes");
    s.keys(":nunmap <leader>x<CR>");
    assert!(
        s.vim
            .message()
            .is_some_and(|(m, error)| m.starts_with("E31") && error)
    );
    s.keys(":mapclear<CR>:map<CR>");
    assert_eq!(
        s.vim.message().map(|(m, _)| m.to_owned()).as_deref(),
        Some("No mapping found")
    );
}

#[test]
fn default_leader_mapping_formats() {
    let mut s = Session::new("|abc");
    s.keys("<Space>cf");
    assert_eq!(s.host.events, vec![VimEvent::Format(None)]);
    let mut s = Session::new("a\n|b\nc\nd");
    s.keys("Vj<Space>cf");
    assert_eq!(s.host.events, vec![VimEvent::Format(Some((1, 2)))]);
}

#[test]
fn macros_and_normal_go_through_mappings() {
    let mut s = Session::new("|abcdef");
    s.keys(":nnoremap Q x<CR>").keys("qaQq").keys("@a");
    assert_eq!(s.show(), "|cdef");
    s.keys(":normal QQ<CR>");
    assert_eq!(s.show(), "|ef");
    s.keys(".");
    assert_eq!(s.show(), "|f");
}
