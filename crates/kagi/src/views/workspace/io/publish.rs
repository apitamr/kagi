/*!
 * Publishing to a broker from a table tab: a dialog that runs the query tab's own
 * command, so the connection's safe mode asks, approves or refuses it as it would a typed one.
 */

use gpui::{App, Context, Entity, Focusable as _, SharedString, Window, div, prelude::*, px};
use kagi_core::{Engine, QueryRequest, exchange_publish_command, produce_command, publish_command};
use ui::{
    Checkbox, Field, Form, SegmentedControl, TextInput, Toast, ToastVariant, ToggleItem, prelude::*,
};

use crate::state::session::LiveSession;
use crate::views::workspace::ddl::{Question, Warning, confirm_statement};

const WIDTH: f32 = 520.;
const PAYLOAD_ROWS: usize = 6;

/// What the dialog starts with: a selected message's, or a topic's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// Where it goes: a topic, a subject, a routing key.
    pub topic: String,
    /// The RabbitMQ exchange it goes through; empty for the default one.
    pub exchange: String,
    /// The Kafka key it goes with; empty for none.
    pub key: String,
    pub payload: String,
    /// A payload that isn't text, sent again as it came until replaced by typing.
    pub binary: Option<Vec<u8>>,
    pub qos: u8,
    pub retain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broker {
    Mqtt,
    Nats,
    /// An exchange too, and the topic is a routing key.
    Rabbitmq,
    Kafka,
}

impl Broker {
    fn of(engine: Engine) -> Option<Self> {
        match engine {
            Engine::Mqtt => Some(Self::Mqtt),
            Engine::Nats => Some(Self::Nats),
            Engine::Rabbitmq => Some(Self::Rabbitmq),
            Engine::Kafka => Some(Self::Kafka),
            Engine::Postgres
            | Engine::Sqlite
            | Engine::Redis
            | Engine::Mongo
            | Engine::Mysql
            | Engine::Mariadb
            | Engine::Duckdb
            | Engine::Clickhouse
            | Engine::Sqlserver
            | Engine::S3
            | Engine::Turso
            | Engine::Trino
            | Engine::Elastic => None,
        }
    }

    fn topic_field(self) -> (&'static str, &'static str) {
        match self {
            Self::Mqtt => ("Topic", "e.g. factory/line-1/cmd"),
            Self::Nats => ("Subject", "e.g. orders.eu.created"),
            Self::Rabbitmq => ("Routing key", "e.g. order.created.eu, or a queue's name"),
            Self::Kafka => ("Topic", "e.g. orders"),
        }
    }
}

struct PublishForm {
    exchange: Option<Entity<TextInput>>,
    topic: Entity<TextInput>,
    key: Option<Entity<TextInput>>,
    payload: Entity<TextInput>,
    /// See [`Draft::binary`].
    binary: Option<Vec<u8>>,
    qos: u8,
    retain: bool,
    broker: Broker,
}

impl Render for PublishForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let qos = SegmentedControl::new("publish-qos")
            .small()
            .items(["0", "1", "2"].map(|n| ToggleItem::new(n).label(n)))
            .value(SharedString::from(self.qos.to_string()))
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Ok(qos) = value.parse() {
                    this.qos = qos;
                    cx.notify();
                }
            }));
        let retain = Checkbox::new("publish-retain")
            .label("Retain: the broker keeps it for new subscribers")
            .checked(self.retain)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                this.retain = *on;
                cx.notify();
            }));
        let payload = match &self.binary {
            Some(bytes) => div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().colors.muted_foreground)
                        .child(format!(
                            "{} bytes, not text: sent as they came",
                            bytes.len()
                        )),
                )
                .child(
                    Button::new("publish-type-payload")
                        .label("Type one instead")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.binary = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
            None => self.payload.clone().into_any_element(),
        };
        let mut form = Form::new().rows();
        if let Some(exchange) = &self.exchange {
            form = form.field(Field::new(exchange.clone()).label("Exchange"));
        }
        form = form.field(Field::new(self.topic.clone()).label(self.broker.topic_field().0));
        if let Some(key) = &self.key {
            form = form.field(Field::new(key.clone()).label("Key"));
        }
        form = form.field(Field::new(payload).label("Payload"));
        if self.broker == Broker::Mqtt {
            form = form
                .field(Field::new(qos).label("QoS"))
                .field(Field::new(retain));
        }
        form
    }
}

struct Outgoing {
    command: String,
    to: String,
}

impl PublishForm {
    /// Retained and empty for Clear retained; `None` when it names nowhere to go.
    fn outgoing(&self, clear_retained: bool, cx: &App) -> Option<Outgoing> {
        let payload = if clear_retained {
            Vec::new()
        } else {
            self.binary
                .clone()
                .unwrap_or_else(|| self.payload.read(cx).text().as_bytes().to_vec())
        };
        let topic = self.topic.read(cx).text().trim().to_owned();
        if let Some(exchange) = &self.exchange {
            let exchange = exchange.read(cx).text().trim().to_owned();
            // The default exchange routes by the key alone.
            if exchange.is_empty() && topic.is_empty() {
                return None;
            }
            let command = exchange_publish_command(&exchange, &topic, &payload);
            let to = if exchange.is_empty() { topic } else { exchange };
            return Some(Outgoing { command, to });
        }
        if topic.is_empty() {
            return None;
        }
        if let (Broker::Kafka, Some(key)) = (self.broker, &self.key) {
            let key = key.read(cx).text().to_owned();
            let key = (!key.is_empty()).then_some(key.as_bytes());
            return Some(Outgoing {
                command: produce_command(&topic, key, &payload),
                to: topic,
            });
        }
        Some(Outgoing {
            command: publish_command(&topic, &payload, self.qos, clear_retained || self.retain),
            to: topic,
        })
    }
}

/// Opens the dialog over `session`, filled from `draft`.
pub fn open(session: LiveSession, draft: Draft, window: &mut Window, cx: &mut App) {
    // Only a table a broker's driver declares publishes, so this is one.
    let Some(broker) = Broker::of(session.engine()) else {
        return;
    };
    let mqtt = broker == Broker::Mqtt;
    let mut input = |placeholder: &'static str, text: String, rows: Option<usize>| {
        cx.new(|cx| {
            let mut input = TextInput::new(window, cx).placeholder(placeholder).small();
            if let Some(rows) = rows {
                input = input.multi_line(rows);
            }
            input.set_text(text, cx);
            input
        })
    };
    let topic = input(broker.topic_field().1, draft.topic, None);
    let exchange = (broker == Broker::Rabbitmq).then(|| {
        input(
            "Empty or amq.default: to the queue the key names",
            draft.exchange,
            None,
        )
    });
    let key =
        (broker == Broker::Kafka).then(|| input("Optional; picks the partition", draft.key, None));
    let payload = input(
        "Text or JSON; empty sends an empty message",
        draft.payload,
        Some(PAYLOAD_ROWS),
    );
    let first = exchange.clone().unwrap_or_else(|| topic.clone());
    let form = cx.new(|_| PublishForm {
        exchange,
        topic,
        key,
        payload,
        binary: draft.binary,
        qos: if mqtt { draft.qos.min(2) } else { 0 },
        retain: mqtt && draft.retain,
        broker,
    });
    window.open_dialog(cx, move |dialog, _, _| {
        let (publish, clear) = (form.clone(), form.clone());
        let session = session.clone();
        let clear_session = session.clone();
        let mut dialog = dialog
            .title("Publish a message")
            .width(px(WIDTH))
            .child(form.clone());
        if mqtt {
            dialog = dialog.footer(
                div().debug_selector(|| "clear-retained".into()).child(
                    Button::new("clear-retained")
                        .label("Clear retained")
                        .outline()
                        .xsmall()
                        .tooltip(
                            "Publish an empty retained message: the broker forgets the topic's",
                        )
                        .on_click(move |_, window, cx| {
                            let outgoing = clear.read(cx).outgoing(true, cx);
                            send(&clear_session, outgoing, window, cx);
                        }),
                ),
            );
        }
        dialog
            .footer(div().flex_1())
            .footer(
                Button::new("cancel-publish")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                div().debug_selector(|| "publish".into()).child(
                    Button::new("publish").label("Publish").xsmall().on_click(
                        move |_, window, cx| {
                            let outgoing = publish.read(cx).outgoing(false, cx);
                            send(&session, outgoing, window, cx);
                        },
                    ),
                ),
            )
    });
    let focus = first.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}

/// Publishes, asking first where the safe mode does.
fn send(session: &LiveSession, outgoing: Option<Outgoing>, window: &mut Window, cx: &mut App) {
    let Some(Outgoing { command, to }) = outgoing else {
        window.push_toast(
            cx,
            Toast::new("Name where to publish to").variant(ToastVariant::Warning),
        );
        return;
    };
    let run = {
        let (session, command) = (session.clone(), command.clone());
        move |window: &mut Window, cx: &mut App| run(&session, command, window, cx)
    };
    let mode = session.safe_mode();
    if mode.asks() {
        let question = Question {
            warning: Warning::SafeMode(mode),
            title: format!("Publish to {to}?").into(),
            description: "It goes to every subscriber.".into(),
            sql: Some(command),
            action: "Publish",
            destructive: false,
        };
        confirm_statement(question, run, window, cx);
    } else {
        run(window, cx);
    }
}

fn run(session: &LiveSession, command: String, window: &mut Window, cx: &mut App) {
    let (_, task) = session.run(
        QueryRequest {
            text: command,
            row_limit: Some(1),
        },
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let outcome = task.await;
            cx.update(|window, cx| match outcome {
                Ok((result, _)) => {
                    let said = result
                        .rows
                        .first()
                        .and_then(|row| row.last())
                        .and_then(kagi_core::Value::cell_text)
                        .map_or_else(|| "published".to_owned(), std::borrow::Cow::into_owned);
                    window.close_dialog(cx);
                    window.push_toast(cx, Toast::new(capitalized(&said)));
                }
                Err(error) => {
                    window.push_toast(
                        cx,
                        Toast::new("Not published")
                            .description(error.to_string())
                            .variant(ToastVariant::Destructive),
                    );
                }
            })
            .ok();
        })
        .detach();
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::{TestAppContext, VisualTestContext};
    use kagi_core::{
        BrowseRequest, Canceller, Catalog, EditTarget, Engine, Result, ResultSet, RowChange,
        SafeMode, Session, TableStructure,
    };

    use super::*;
    use crate::state::session::testing::NoCancel;

    struct Noting(Arc<Mutex<Vec<String>>>);

    impl Session for Noting {
        fn canceller(&self) -> Arc<dyn Canceller> {
            Arc::new(NoCancel)
        }
        fn catalog(&mut self) -> Result<Catalog> {
            Ok(Catalog::default())
        }
        fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
            Ok(TableStructure::default())
        }
        fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
            self.0.lock().unwrap().push(request.text.clone());
            Ok(ResultSet::default())
        }
        fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
            Ok(ResultSet::default())
        }
        fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
            Ok(0)
        }
        fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
            Ok(0)
        }
    }

    fn broker(
        cx: &mut TestAppContext,
    ) -> (LiveSession, Arc<Mutex<Vec<String>>>, &mut VisualTestContext) {
        cx.update(ui::init);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let session = LiveSession::new(Box::new(Noting(ran.clone())));
        cx.update(|cx| {
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let blank = cx.new(|_| gpui::Empty);
            ui::Root::new(blank, window, cx)
        });
        (session, ran, cx)
    }

    #[gpui::test]
    fn a_nats_server_s_dialog_has_no_qos_or_retain(cx: &mut TestAppContext) {
        let (session, ran, cx) = broker(cx);
        cx.update(|_, cx| session.set_safe_mode(Engine::Mqtt, SafeMode::Off, cx));
        cx.update(|window, cx| open(session.clone(), Draft::default(), window, cx));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert!(cx.debug_bounds("clear-retained").is_some(), "MQTT's has it");
        cx.update(ui::WindowExt::close_dialog);
        cx.update(|_, cx| session.set_safe_mode(Engine::Nats, SafeMode::Off, cx));
        let draft = Draft {
            topic: "orders.eu".into(),
            payload: "{}".into(),
            qos: 2,
            retain: true,
            ..Draft::default()
        };
        cx.update(|window, cx| open(session.clone(), draft, window, cx));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("clear-retained").is_none(),
            "nothing is retained"
        );
        let button = cx.debug_bounds("publish").expect("Publish shows");
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(*ran.lock().unwrap(), [r#"PUBLISH "orders.eu" "{}""#]);
    }

    fn to(topic: &str, payload: &[u8], qos: u8, retain: bool) -> Outgoing {
        Outgoing {
            command: publish_command(topic, payload, qos, retain),
            to: topic.into(),
        }
    }

    #[gpui::test]
    fn publishing_runs_the_command_and_asks_where_the_safe_mode_does(cx: &mut TestAppContext) {
        let (session, ran, cx) = broker(cx);
        cx.update(|window, cx| send(&session, Some(to("a b", b"{\"t\":1}", 1, true)), window, cx));
        cx.run_until_parked();
        assert_eq!(
            *ran.lock().unwrap(),
            [r#"PUBLISH "a b" "{\"t\":1}" QOS 1 RETAIN"#]
        );

        cx.update(|_, cx| session.set_safe_mode(Engine::Mqtt, SafeMode::Ask, cx));
        cx.update(|window, cx| send(&session, Some(to("s", b"", 0, true)), window, cx));
        assert!(cx.has_pending_prompt(), "a publish is a change");
        cx.simulate_prompt_answer("Publish");
        cx.run_until_parked();
        assert_eq!(
            ran.lock().unwrap().last().map(String::as_str),
            Some(r#"PUBLISH "s" "" RETAIN"#)
        );

        cx.update(|window, cx| send(&session, None, window, cx));
        cx.run_until_parked();
        assert_eq!(ran.lock().unwrap().len(), 2, "no topic, nothing sent");

        // Bytes that aren't text go as they came, never as their hex.
        cx.update(|_, cx| session.set_safe_mode(Engine::Mqtt, SafeMode::Off, cx));
        cx.update(|window, cx| send(&session, Some(to("b", &[0xA1, 0x01], 0, false)), window, cx));
        cx.run_until_parked();
        assert_eq!(
            ran.lock().unwrap().last().map(String::as_str),
            Some(r#"PUBLISH "b" "\xa1\x01""#)
        );
    }

    #[gpui::test]
    fn a_rabbitmq_server_s_dialog_publishes_through_an_exchange(cx: &mut TestAppContext) {
        let (session, ran, cx) = broker(cx);
        cx.update(|_, cx| session.set_safe_mode(Engine::Rabbitmq, SafeMode::Off, cx));
        let draft = Draft {
            exchange: "orders".into(),
            topic: "order.created.eu".into(),
            payload: "{}".into(),
            ..Draft::default()
        };
        cx.update(|window, cx| open(session.clone(), draft, window, cx));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert!(cx.debug_bounds("clear-retained").is_none());
        let button = cx.debug_bounds("publish").expect("Publish shows");
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            *ran.lock().unwrap(),
            [r#"PUBLISH "orders" "order.created.eu" "{}""#]
        );
    }

    #[gpui::test]
    fn a_kafka_cluster_s_dialog_produces_with_its_key(cx: &mut TestAppContext) {
        let (session, ran, cx) = broker(cx);
        cx.update(|_, cx| session.set_safe_mode(Engine::Kafka, SafeMode::Off, cx));
        let draft = Draft {
            topic: "orders".into(),
            key: "ord_9".into(),
            payload: "{}".into(),
            ..Draft::default()
        };
        cx.update(|window, cx| open(session.clone(), draft, window, cx));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let button = cx.debug_bounds("publish").expect("Publish shows");
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            *ran.lock().unwrap(),
            [r#"PRODUCE "orders" KEY "ord_9" "{}""#]
        );
    }
}
