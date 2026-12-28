use std::path::Path;

use gpui::{App, Entity, TestAppContext, VisualTestContext};

use kagi_core::{AnswerEnd, ConnectionId, Exchange, SavedChats};

use super::{
    QueryTab, TabView, Workspace,
    keep::Kept,
    panes::assistant_pane::AssistantPane,
    tests::{active, open, open_with, tab_labels},
};
use crate::{platform::assistant::fake, state::app_settings};

/// The assistant opened over a workspace, asking the service at `url`.
fn ask_at(
    url: String,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<AssistantPane> {
    cx.update(|_, cx| {
        app_settings::update(
            |settings| {
                settings.assistant.url = url;
                settings.assistant.model = "made-up".into();
            },
            cx,
        )
        .unwrap();
    });
    workspace.update_in(cx, Workspace::toggle_assistant);
    cx.run_until_parked();
    workspace
        .read_with(cx, |workspace, _| workspace.assistant_pane())
        .expect("the pane")
}

#[gpui::test]
fn an_answer_s_query_opens_in_a_tab_and_no_row_is_sent(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.set_sql("SELECT * FROM users", cx);
        tab.run("SELECT * FROM users".into(), window, cx);
    });
    cx.run_until_parked();
    let (url, served) = fake::answering(
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Here:\\n```sql\\nSELECT 42\"}}]}\n\n\
         data: {\"choices\":[{\"delta\":{\"content\":\"\\n```\"}}]}\n\ndata: [DONE]\n\n",
    );
    let pane = ask_at(url, &workspace, cx);
    cx.simulate_input("count them");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert_eq!(
        pane.read_with(cx, |pane, _| pane.answers()),
        [("Here:\n```sql\nSELECT 42\n```".to_owned(), None)]
    );
    let (_, sent) = served.join().unwrap();
    for told in ["count them", "users(id INTEGER PK", "SELECT * FROM users"] {
        assert!(sent.contains(told), "{told}: {sent}");
    }
    for kept in ["ana", "shop", "a.db"] {
        assert!(!sent.contains(kept), "{kept}: {sent}");
    }

    let button = cx.debug_bounds("open-answer").expect("its button");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx).len(), 2, "beside the user's own");
    let opened = active(&workspace, cx);
    assert_eq!(opened.read_with(cx, QueryTab::editor_text), "SELECT 42");
    assert_eq!(
        opened.read_with(cx, |tab, _| tab.state().clone()),
        super::tabs::tab::RunState::Idle,
        "not run"
    );
}

#[gpui::test]
fn a_question_refused_goes_back_to_the_box(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let (url, _served) = fake::answering("401 Unauthorized", "{\"error\":\"Bad key\"}");
    let pane = ask_at(url, &workspace, cx);
    cx.simulate_input("count them");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let refused = "The AI service refused the API key (401): Bad key".to_owned();
    assert_eq!(
        pane.read_with(cx, |pane, _| pane.answers()),
        [(String::new(), Some(refused))]
    );
    assert_eq!(pane.read_with(cx, AssistantPane::typed), "count them");
}

#[gpui::test]
fn it_sends_nothing_until_set_up_and_hides_with_its_chat_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let pane = ask_at(String::new(), &workspace, cx);
    cx.simulate_input("count them");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(pane.read_with(cx, |pane, _| pane.answers()), []);

    workspace.update_in(cx, Workspace::toggle_assistant);
    cx.run_until_parked();
    assert!(
        workspace.update_in(cx, |workspace, window, cx| match workspace.active_tab() {
            Some(TabView::Query(tab)) => tab.read(cx).has_focus(window, cx),
            _ => false,
        }),
        "the tab has the focus back"
    );
    workspace.update_in(cx, Workspace::toggle_assistant);
    let again = workspace.read_with(cx, |workspace, _| workspace.assistant_pane());
    assert_eq!(again, Some(pane));
}

#[gpui::test]
fn a_query_cut_short_can_t_be_opened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let (url, _served) = fake::answering(
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"```sql\\nDELETE FROM users WHERE a = 1\"},\
         \"finish_reason\":\"length\"}]}\n\n",
    );
    let pane = ask_at(url, &workspace, cx);
    cx.simulate_input("clean up");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(pane.read_with(cx, |pane, _| pane.answers()).len(), 1);
    assert!(cx.debug_bounds("open-answer").is_none());
}

#[gpui::test]
fn it_is_told_the_statement_that_failed_until_that_is_gone(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let failed = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        tab.read_with(cx, |tab, cx| tab.asked_about(cx).1)
            .map(|failed| failed.statement)
    };
    tab.update_in(cx, |tab, window, cx| {
        tab.set_sql("SELECT 1; SELECT * FROM nowhere; SELECT 2", cx);
        tab.run_script(window, cx);
    });
    assert_eq!(failed(cx).as_deref(), Some("SELECT * FROM nowhere"));
    tab.update_in(cx, |tab, _, cx| tab.set_sql("SELECT 1", cx));
    assert_eq!(failed(cx), None);
    tab.update_in(cx, |tab, window, cx| {
        tab.set_sql("SELECT 1; SELECT nope", cx);
        tab.run("SELECT nope".into(), window, cx);
    });
    assert_eq!(failed(cx).as_deref(), Some("SELECT nope"));
    tab.update_in(cx, |tab, window, cx| tab.run("SELECT 1".into(), window, cx));
    assert_eq!(failed(cx), None, "a run that went well");
    tab.update_in(cx, |tab, window, cx| {
        tab.set_sql("SELECT gone", cx);
        tab.explain_statement("SELECT gone", window, cx);
    });
    assert_eq!(failed(cx).as_deref(), Some("SELECT gone"));
}

/// The chat kept in `dir` for the connection the tests open.
fn kept_chat(dir: &Path) -> Kept {
    let (chat, error) = SavedChats::open(Some(dir), &ConnectionId("w".into()));
    assert_eq!(error, None);
    Kept {
        chat,
        ..Kept::in_memory()
    }
}

/// What was answered in the latest chat.
fn answers(kept: Kept) -> Vec<String> {
    let chat = kept.chat.chat(kept.chat.latest()).into_iter();
    chat.map(|exchange| exchange.answer).collect()
}

#[gpui::test]
fn an_answer_cut_by_quitting_is_kept_as_far_as_it_came(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let chats = dir.path().join("chats");
    let (workspace, cx) = open_with(&dir.path().join("a.db"), kept_chat(&chats), cx);
    let pane = ask_at("http://localhost:1/v1".into(), &workspace, cx);
    pane.update(cx, |pane, cx| pane.arrive("why?", "becau", cx));
    TestAppContext::update(cx, App::shutdown);
    assert_eq!(answers(kept_chat(&chats)), ["becau"]);
}

#[gpui::test]
fn a_chat_comes_back_and_goes_on_until_it_is_deleted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let chats = dir.path().join("chats");
    let (mut before, _) = SavedChats::open(Some(&chats), &ConnectionId("w".into()));
    assert_eq!(before.chats(), []);
    let earlier = Exchange {
        answer: "**everyone**".into(),
        end: Some(AnswerEnd::Whole),
        ..Exchange::new("who?".into(), "http://elsewhere:1".into())
    };
    before.add(&earlier).unwrap();

    let (workspace, cx) = open_with(&dir.path().join("a.db"), kept_chat(&chats), cx);
    let (url, served) = fake::answering(
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"two\"}}]}\n\ndata: [DONE]\n\n",
    );
    let pane = ask_at(url, &workspace, cx);
    cx.simulate_input("how many?");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let (_, sent) = served.join().unwrap();
    assert!(
        !sent.contains("everyone"),
        "said to another service: {sent}"
    );
    assert_eq!(answers(kept_chat(&chats)), ["**everyone**", "two"]);

    let delete = cx.debug_bounds("delete-chat").expect("its button");
    cx.simulate_click(delete.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(pane.read_with(cx, |pane, _| pane.answers()), []);
    assert_eq!(answers(kept_chat(&chats)), Vec::<String>::new());
}

#[gpui::test]
fn only_a_web_link_of_an_answer_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let (url, _served) = fake::answering(
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"see\"}}]}\n\ndata: [DONE]\n\n",
    );
    let pane = ask_at(url, &workspace, cx);
    cx.simulate_input("where?");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let text = pane
        .read_with(cx, |pane, _| pane.first_part())
        .expect("the text");
    text.update(cx, |_, cx| {
        cx.emit(ui::RichTextEvent::LinkClicked("file:///etc/passwd".into()));
    });
    assert_eq!(cx.opened_url(), None);
    text.update(cx, |_, cx| {
        cx.emit(ui::RichTextEvent::LinkClicked("https://kagi.sh".into()));
    });
    assert_eq!(cx.opened_url().as_deref(), Some("https://kagi.sh"));
}

#[gpui::test]
fn the_context_used_is_told_and_a_question_kept_within_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let answer = "data: {\"choices\":[{\"delta\":{\"content\":\"two\"},\"finish_reason\":\"stop\"}]}\n\n\
                  data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1500,\"completion_tokens\":500}}\n\n\
                  data: [DONE]\n\n";
    let running = "{\"models\":[{\"name\":\"made-up\",\"context_length\":4000}]}";
    let turn = [("200 OK", answer), ("200 OK", running)];
    let (url, served) = fake::answering_each([turn, turn].concat());
    let pane = ask_at(url, &workspace, cx);
    let context = |cx: &mut VisualTestContext| pane.read_with(cx, AssistantPane::context_used);
    assert_eq!(context(cx), None);
    cx.simulate_input("count them");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(context(cx), Some((2000, Some(4000))));
    assert!(cx.debug_bounds("assistant-context").is_some());

    // Too long for it, so only the start is sent.
    let tab = active(&workspace, cx);
    let long = format!("SELECT '{}'", "é".repeat(20_000));
    tab.update_in(cx, |tab, _, cx| tab.set_sql(&long, cx));
    cx.simulate_input("shorten it");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let asked = served.join().unwrap();
    assert!(asked[2].1.contains("(only its start)"));
    assert!(asked[2].1.len() < 10_000, "{}", asked[2].1.len());

    let delete = cx.debug_bounds("delete-chat").expect("its button");
    cx.simulate_click(delete.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(context(cx), None);
}

#[gpui::test]
fn a_new_chat_starts_afresh_and_the_earlier_one_is_a_click_away(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let chats = dir.path().join("chats");
    let (workspace, cx) = open_with(&dir.path().join("a.db"), kept_chat(&chats), cx);
    let answer = "data: {\"choices\":[{\"delta\":{\"content\":\"two\"}}]}\n\ndata: [DONE]\n\n";
    let (url, served) = fake::answering_each(vec![("200 OK", answer)]);
    let pane = ask_at(url, &workspace, cx);
    let shown = |cx: &mut VisualTestContext| {
        let answers = pane.read_with(cx, |pane, _| pane.answers()).into_iter();
        answers.map(|(answer, _)| answer).collect::<Vec<_>>()
    };
    let click = |at: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(at).expect("its button");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    // An answer still arriving is kept as far as it came.
    pane.update(cx, |pane, cx| pane.arrive("the first question", "one", cx));
    cx.run_until_parked();
    click("new-chat", cx);
    assert_eq!(shown(cx), Vec::<String>::new());

    cx.simulate_input("second?");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let sent = &served.join().unwrap()[0].1;
    assert!(!sent.contains("the first question"), "{sent}");
    assert_eq!(shown(cx), ["two"]);
    assert_eq!(answers(kept_chat(&chats)), ["two"]);

    // The newest is first in the menu.
    click("chats", cx);
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert_eq!(shown(cx), ["one"]);

    click("delete-chat", cx);
    assert_eq!(shown(cx), Vec::<String>::new());
    let left: Vec<String> = kept_chat(&chats)
        .chat
        .chats()
        .into_iter()
        .map(|(_, title)| title)
        .collect();
    assert_eq!(left, ["second?"]);
}
