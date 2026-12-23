//! A page of documents (MongoDB's) as cards and as one array.

use std::sync::{Arc, Mutex};

use gpui::{TestAppContext, VisualTestContext};
use kagi_core::{
    BrowseRequest, Canceller, Catalog, DocumentChange, EditTarget, QueryRequest, Result, ResultSet,
    RowChange, Session, TableStructure, Value,
};

use super::{
    Kept,
    tests::{open_users, open_wrapped},
};
use crate::views::workspace::{
    panes::{
        document_cards::{DocumentCards, DocumentCardsEvent},
        json_pane::DataView,
    },
    tabs::table_tab::TableTab,
};

type Saved = Arc<Mutex<Vec<DocumentChange>>>;

/// A SQLite session whose pages are documents too, `id` their `_id`.
struct Documents(Box<dyn Session>, Saved);

impl Session for Documents {
    fn canceller(&self) -> Arc<dyn Canceller> {
        self.0.canceller()
    }
    fn catalog(&mut self) -> Result<Catalog> {
        self.0.catalog()
    }
    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        self.0.structure(namespace, table)
    }
    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        self.0.execute(request)
    }
    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let mut page = self.0.browse(request)?;
        let documents = page
            .rows
            .iter()
            .map(|row| {
                // The seed's values are plain text, which Debug quotes as JSON does.
                let text = |value: Option<&Value>| match value {
                    Some(Value::Text(text)) => format!("{text:?}"),
                    _ => "null".to_owned(),
                };
                let id = match row.first() {
                    Some(Value::Int(id)) => *id,
                    _ => 0,
                };
                format!(
                    r#"{{"_id":{id},"name":{},"note":{}}}"#,
                    text(row.get(1)),
                    text(row.get(2))
                )
            })
            .collect();
        page.documents = Some(documents);
        Ok(page)
    }
    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        self.0.count(request)
    }
    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.0.apply(target, changes)
    }
    fn apply_documents(&mut self, _: &EditTarget, changes: &[DocumentChange]) -> Result<u64> {
        let mut saved = self.1.lock().map_err(|_| kagi_core::Error::Cancelled)?;
        /*
         * A document named "fail" fails, those before it saved, as on a
         * server without transactions.
         */
        for (done, change) in changes.iter().enumerate() {
            if matches!(change, DocumentChange::Insert { document } if document.contains(r#""fail""#))
            {
                return Err(kagi_core::Error::PartlySaved {
                    done,
                    message: "It failed.".into(),
                });
            }
            saved.push(change.clone());
        }
        Ok(changes.len() as u64)
    }
}

fn open_documents(
    cx: &mut TestAppContext,
) -> (
    gpui::Entity<TableTab>,
    Saved,
    &mut VisualTestContext,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let saved = Saved::default();
    let recorder = saved.clone();
    let (workspace, cx) = open_wrapped(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[],
        move |session| Box::new(Documents(session, recorder)),
        cx,
    );
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.set_data_view(DataView::Json, window, cx);
    });
    cx.run_until_parked();
    (tab, saved, cx, dir)
}

fn cards(tab: &gpui::Entity<TableTab>, cx: &mut VisualTestContext) -> gpui::Entity<DocumentCards> {
    tab.read_with(cx, |tab, _| tab.json().cards().cloned())
        .expect("the documents show as cards")
}

#[gpui::test]
fn a_document_card_edited_alone_saves_only_its_changes(cx: &mut TestAppContext) {
    let (tab, saved, cx, _dir) = open_documents(cx);
    let cards = cards(&tab, cx);
    cards.update_in(cx, |cards, window, cx| cards.edit(1, window, cx));
    cards.read_with(cx, |cards, cx| {
        assert_eq!(cards.editing(), Some(1));
        assert!(!cards.is_dirty(cx), "nothing typed yet");
    });
    cards.update(cx, |cards, cx| {
        cards.type_text(r#"{"_id": 2, "name": "Bo", "note": "hi"}"#, cx);
    });
    cards.update_in(cx, |cards, window, cx| cards.edit(0, window, cx));
    cards.read_with(cx, |cards, _| assert_eq!(cards.editing(), Some(1)));
    tab.read_with(cx, |tab, cx| assert!(tab.has_unapplied(cx)));
    cards.update(cx, DocumentCards::update);
    cx.run_until_parked();
    assert_eq!(
        *saved.lock().unwrap(),
        [DocumentChange::Update {
            id: "2".into(),
            set: vec![("name".into(), r#""Bo""#.into())],
            unset: vec![],
        }]
    );
    cards.read_with(cx, |cards, _| assert_eq!(cards.editing(), None));
}

#[gpui::test]
fn a_cards_editor_takes_vim_keys_and_keeps_escape(cx: &mut TestAppContext) {
    let (tab, _saved, cx, _dir) = open_documents(cx);
    cx.update(|window, cx| {
        crate::state::app_settings::change(|settings| settings.vim_mode = true, window, cx);
    });
    let cards = cards(&tab, cx);
    cards.update_in(cx, |cards, window, cx| cards.edit(0, window, cx));
    cx.run_until_parked();
    // Normal mode: these move and delete, and type nothing.
    cx.simulate_keystrokes("j x");
    cards.read_with(cx, |cards, cx| assert!(cards.is_dirty(cx), "x deleted"));
    cx.simulate_keystrokes("u i escape j");
    cx.run_until_parked();
    cards.read_with(cx, |cards, cx| {
        assert_eq!(cards.editing(), Some(0), "Escape left insert mode only");
        assert!(!cards.is_dirty(cx), "j moved, it didn't type");
    });
}

#[gpui::test]
fn edit_all_saves_the_page_and_shows_cards_again(cx: &mut TestAppContext) {
    let (tab, saved, cx, _dir) = open_documents(cx);
    let cards = cards(&tab, cx);
    cards.update(cx, |_, cx| cx.emit(DocumentCardsEvent::EditAll));
    cx.run_until_parked();
    tab.read_with(cx, |tab, cx| {
        assert!(tab.json().is_whole());
        let text = tab.json().text(cx).expect("the editor");
        assert!(text.trim_start().starts_with('['), "{text}");
    });
    tab.update(cx, |tab, cx| {
        tab.json().type_text(
            r#"[{"_id": 1, "name": "ana"}, {"_id": 2, "name": "bo", "note": "hi"},
                {"_id": "cy", "name": "cy"}]"#,
            cx,
        );
    });
    tab.update_in(cx, TableTab::apply_json);
    cx.run_until_parked();
    assert_eq!(
        *saved.lock().unwrap(),
        [
            DocumentChange::Update {
                id: "1".into(),
                set: vec![],
                unset: vec!["note".into()],
            },
            DocumentChange::Insert {
                document: r#"{"_id": "cy", "name": "cy"}"#.into(),
            },
        ]
    );
    tab.read_with(cx, |tab, _| {
        assert!(!tab.json().is_whole(), "cards again once saved");
    });
}

#[gpui::test]
fn a_save_stopped_part_way_keeps_the_typing_with_the_new_ids(cx: &mut TestAppContext) {
    let (tab, saved, cx, _dir) = open_documents(cx);
    let cards = cards(&tab, cx);
    cards.update(cx, |_, cx| cx.emit(DocumentCardsEvent::EditAll));
    cx.run_until_parked();
    tab.update(cx, |tab, cx| {
        let page = tab.json().text(cx).expect("the editor");
        let end = page.rfind(']').expect("an array");
        let typed = format!(
            "{},\n  {{\n    \"name\": \"new\"\n  }},\n  {{\"name\": \"fail\"}}\n]",
            page[..end].trim_end()
        );
        tab.json().type_text(&typed, cx);
    });
    tab.update_in(cx, TableTab::apply_json);
    cx.run_until_parked();
    let saved_now = saved;
    let saved = saved_now.lock().unwrap().clone();
    let [DocumentChange::Insert { document }] = saved.as_slice() else {
        panic!("only the first new document saved: {saved:?}");
    };
    assert!(document.contains(r#""_id": {"$oid": ""#), "{document}");
    tab.read_with(cx, |tab, cx| {
        assert!(tab.json().is_whole(), "still editing the page");
        assert!(tab.has_unapplied(cx), "the typing kept");
        assert_eq!(
            tab.json().typed_over().map(<[String]>::len),
            Some(3),
            "the page typed over, with the document written"
        );
        let text = tab.json().text(cx).expect("the editor");
        assert_eq!(text.matches("$oid").count(), 2, "{text}");
        assert!(
            text.contains(document.as_str()),
            "the saved document as typed, its _id in it: {text}"
        );
    });
    tab.update(cx, |tab, cx| {
        let text = tab.json().text(cx).expect("the editor");
        tab.json()
            .type_text(&text.replace(r#""fail""#, r#""fine""#), cx);
    });
    tab.update_in(cx, TableTab::apply_json);
    cx.run_until_parked();
    let saved = saved_now.lock().unwrap().clone();
    let [_, DocumentChange::Insert { document }] = saved.as_slice() else {
        panic!("the one left saved: {saved:?}");
    };
    assert!(document.contains(r#""fine""#), "{document}");
}

#[gpui::test]
fn a_refused_page_keeps_the_typing_as_typed(cx: &mut TestAppContext) {
    let (tab, saved, cx, _dir) = open_documents(cx);
    let cards = cards(&tab, cx);
    cards.update(cx, |_, cx| cx.emit(DocumentCardsEvent::EditAll));
    cx.run_until_parked();
    let typed = r#"[{"_id": 9, "name": "ana"}, {"_id": 2, "name": "bo"}, {"name": "new"}]"#;
    tab.update(cx, |tab, cx| tab.json().type_text(typed, cx));
    tab.update_in(cx, TableTab::apply_json);
    cx.run_until_parked();
    assert!(saved.lock().unwrap().is_empty());
    tab.read_with(cx, |tab, cx| {
        assert!(
            tab.edit_error()
                .is_some_and(|error| error.contains("_id changed"))
        );
        assert_eq!(tab.json().text(cx).as_deref(), Some(typed), "no _id put in");
    });
}

#[gpui::test]
fn a_bad_document_is_refused_and_nothing_saved(cx: &mut TestAppContext) {
    let (tab, saved, cx, _dir) = open_documents(cx);
    let cards = cards(&tab, cx);
    cards.update_in(cx, |cards, window, cx| cards.edit(0, window, cx));
    cards.update(cx, |cards, cx| {
        cards.type_text(r#"{"_id": 9, "name": "x"}"#, cx);
    });
    cards.update(cx, DocumentCards::update);
    cx.run_until_parked();
    assert!(saved.lock().unwrap().is_empty());
    tab.read_with(cx, |tab, _| {
        let error = tab.edit_error().expect("says why");
        assert!(error.contains("_id can't change"), "{error}");
    });
    cards.read_with(cx, |cards, _| {
        assert_eq!(cards.editing(), Some(0), "still open");
    });
}

#[gpui::test]
fn a_field_s_type_is_picked_in_the_card(cx: &mut TestAppContext) {
    use kagi_core::BsonType;
    let (tab, saved, cx, _dir) = open_documents(cx);
    let cards = cards(&tab, cx);
    cards.update_in(cx, |cards, window, cx| cards.edit(0, window, cx));
    let row = cards.read_with(cx, |cards, cx| {
        let (text, _) = cards.edited(cx).expect("editing");
        text.lines()
            .position(|line| line.trim_start().starts_with("\"name\""))
            .expect("a name line")
    });
    cards.update(cx, |cards, cx| cards.go_to_row(row, cx));
    cards.update(cx, |cards, cx| cards.retype(BsonType::Int32, cx));
    cards.read_with(cx, |cards, cx| {
        let (_, note) = cards.edited(cx).expect("editing");
        assert!(
            note.is_some_and(|why| why.contains("whole number")),
            "says why"
        );
    });
    cards.update(cx, |cards, cx| cards.retype(BsonType::Array, cx));
    cards.read_with(cx, |cards, cx| {
        let (text, note) = cards.edited(cx).expect("editing");
        assert!(text.contains(r#""name": ["ana"]"#), "{text}");
        assert_eq!(note, None, "the refusal is gone");
        assert!(cards.is_dirty(cx));
    });
    cards.update(cx, DocumentCards::update);
    cx.run_until_parked();
    assert_eq!(
        *saved.lock().unwrap(),
        [DocumentChange::Update {
            id: "1".into(),
            set: vec![("name".into(), r#"["ana"]"#.into())],
            unset: vec![],
        }]
    );
}

/**
 * A SQLite session that keeps the JSON commands it is sent (MongoDB's)
 * instead of running them.
 */
struct Commands(Box<dyn Session>, Arc<Mutex<Vec<String>>>);

impl Session for Commands {
    fn canceller(&self) -> Arc<dyn Canceller> {
        self.0.canceller()
    }
    fn catalog(&mut self) -> Result<Catalog> {
        self.0.catalog()
    }
    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        self.0.structure(namespace, table)
    }
    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        if request.text.starts_with('{') {
            self.1
                .lock()
                .map_err(|_| kagi_core::Error::Cancelled)?
                .push(request.text.clone());
            return self.0.execute(&QueryRequest::quiet("SELECT 1"));
        }
        self.0.execute(request)
    }
    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        self.0.browse(request)
    }
    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        self.0.count(request)
    }
    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.0.apply(target, changes)
    }
}

#[gpui::test]
fn a_collection_empties_and_drops_by_mongodbs_commands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let keep = sent.clone();
    let (workspace, cx) = open_wrapped(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[],
        move |session| Box::new(Commands(session, keep)),
        cx,
    );
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.drop_objects = false, cx).unwrap();
    });
    let tab = open_users(&workspace, cx);
    workspace.update_in(cx, |w, window, cx| {
        w.change_collection(
            super::ddl::CollectionChange::Empty,
            "main",
            "users",
            window,
            cx,
        );
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| {
        w.change_collection(
            super::ddl::CollectionChange::Drop,
            "main",
            "users",
            window,
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        *sent.lock().unwrap(),
        [
            kagi_core::mongo_empty_command("users"),
            kagi_core::mongo_drop_command("users")
        ]
    );
    let open = workspace.read_with(cx, |w, _| {
        w.documents
            .iter()
            .any(|doc| matches!(&doc.tab, crate::views::workspace::tabs::tab::TabView::Table(t) if *t == tab))
    });
    assert!(!open, "the dropped collection's tab closed");
}
