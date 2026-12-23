//! A connection's backups dialog: its schedule, folder, how many kept, and its last runs.

use gpui::{
    App, AppContext as _, Context, Entity, PathPromptOptions, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use kagi_core::{
    BackupDraft, BackupKind, BackupRun, ConnectionId, ConnectionProfile, WEEKDAYS, backup_refusal,
};
use ui::{Field, Form, SegmentedControl, TextInput, ToggleItem, prelude::*};

use crate::state::backups::{self, Backups};

const WIDTH: f32 = 520.;
const SHORT: f32 = 90.;
const FOLDER: f32 = 240.;
const RUNS_SHOWN: usize = 5;

struct BackupForm {
    connection: ConnectionId,
    backups: Entity<Backups>,
    kind: BackupKind,
    day: u8,
    hours: Entity<TextInput>,
    time: Entity<TextInput>,
    folder: Entity<TextInput>,
    keep: Entity<TextInput>,
    error: Option<SharedString>,
    refusal: Option<&'static str>,
    _follow: Subscription,
}

/// Opens `profile`'s backups.
pub fn open(profile: &ConnectionProfile, window: &mut Window, cx: &mut App) {
    let Some(backups) = backups::current(cx) else {
        return;
    };
    let draft = BackupDraft::of(backups.read(cx).schedule(&profile.id));
    let input = |text: &str, placeholder: &'static str, window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut input = TextInput::new(window, cx).placeholder(placeholder).small();
            input.set_text(text.to_owned(), cx);
            input
        })
    };
    let hours = input(&draft.hours, "6", window, cx);
    let time = input(&draft.time, "02:00", window, cx);
    let folder = input(&draft.folder, "/Users/you/Backups", window, cx);
    let keep = input(&draft.keep, "7", window, cx);
    let form = cx.new(|cx| BackupForm {
        connection: profile.id.clone(),
        _follow: cx.observe(&backups, |_, _, cx| cx.notify()),
        backups,
        kind: draft.kind,
        day: draft.day,
        hours,
        time,
        folder,
        keep,
        error: None,
        refusal: backup_refusal(profile),
    });
    let refused = form.read(cx).refusal.is_some();
    let title = format!("Backups of {}", profile.name);
    window.open_dialog(cx, move |dialog, _, cx| {
        let running = form.read(cx).is_running(cx);
        let off = form.read(cx).kind == BackupKind::Off;
        let (save, now) = (form.clone(), form.clone());
        let dialog = dialog
            .title(title.clone())
            .description(
                "Kagi dumps the database into the folder while it runs, and once more on \
                 start when one fell due while it was closed.",
            )
            .width(px(WIDTH))
            .child(form.clone())
            .footer(
                Button::new("backup-cancel")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            );
        if refused {
            return dialog;
        }
        dialog
            .footer(
                Button::new("backup-now")
                    .label(if running {
                        "Backing up…"
                    } else {
                        "Back up now"
                    })
                    .outline()
                    .xsmall()
                    .disabled(running || off)
                    .on_click(move |_, window, cx| {
                        if now.update(cx, |form, cx| form.save(true, cx)) {
                            window.close_dialog(cx);
                        }
                    }),
            )
            .footer(Button::new("backup-save").label("Save").xsmall().on_click(
                move |_, window, cx| {
                    if save.update(cx, |form, cx| form.save(false, cx)) {
                        window.close_dialog(cx);
                    }
                },
            ))
    });
}

impl BackupForm {
    fn is_running(&self, cx: &App) -> bool {
        self.backups.read(cx).is_running(&self.connection)
    }

    fn draft(&self, cx: &App) -> BackupDraft {
        let text = |input: &Entity<TextInput>| input.read(cx).text().to_string();
        BackupDraft {
            kind: self.kind,
            hours: text(&self.hours),
            time: text(&self.time),
            day: self.day,
            folder: text(&self.folder),
            keep: text(&self.keep),
        }
    }

    /// Whether the dialog may close.
    fn save(&mut self, now: bool, cx: &mut Context<Self>) -> bool {
        let schedule = match self.draft(cx).build() {
            Ok(schedule) => schedule,
            Err(why) => return self.fail(why.into(), cx),
        };
        let connection = self.connection.clone();
        let saved = self.backups.update(cx, |backups, cx| {
            backups.set_schedule(&connection, schedule, cx)?;
            Ok::<_, kagi_core::Error>(!now || backups.run_now(&connection, cx))
        });
        match saved {
            Ok(true) => true,
            Ok(false) => self.fail(
                "Saved; a backup of it is running now, so none more yet".into(),
                cx,
            ),
            Err(error) => self.fail(error.to_string().into(), cx),
        }
    }

    fn fail(&mut self, why: SharedString, cx: &mut Context<Self>) -> bool {
        self.error = Some(why);
        cx.notify();
        false
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Back up here".into()),
        });
        let folder = self.folder.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            folder.update(cx, |input, cx| {
                input.set_text(path.to_string_lossy().into_owned(), cx);
            });
        })
        .detach();
    }

    fn render_runs(&self, cx: &App) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let backups = self.backups.read(cx);
        let runs: Vec<BackupRun> = backups
            .runs(&self.connection)
            .take(RUNS_SHOWN)
            .cloned()
            .collect();
        let running = backups.is_running(&self.connection);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(c.muted_foreground).child("Last backups"))
            .when(running, |this| this.child("Backing up now…"))
            .when(runs.is_empty() && !running, |this| {
                this.child(div().text_color(c.muted_foreground).child("None yet"))
            })
            .children(runs.into_iter().map(move |run| {
                let when = when(run.at);
                let (text, color) = match run.error {
                    None => (format!("{when}  {}", run.file), c.foreground),
                    Some(error) => (format!("{when}  failed: {error}"), c.destructive),
                };
                div().text_color(color).truncate().child(text)
            }))
    }
}

/// `at` (Unix seconds) as local `3 Nov 02:15`.
fn when(at: i64) -> String {
    jiff::Timestamp::from_second(at).map_or_else(
        |_| String::new(),
        |at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-d %b %H:%M")
                .to_string()
        },
    )
}

impl Render for BackupForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        if let Some(why) = self.refusal {
            return div()
                .text_color(c.muted_foreground)
                .child(why)
                .into_any_element();
        }
        let kinds = SegmentedControl::new("backup-kind")
            .small()
            .items(BackupKind::ALL.map(|kind| ToggleItem::new(kind.label()).label(kind.label())))
            .value(self.kind.label())
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Some(kind) = BackupKind::ALL
                    .into_iter()
                    .find(|kind| kind.label() == value.as_ref())
                {
                    this.kind = kind;
                    this.error = None;
                    cx.notify();
                }
            }));
        let form = self.fields(
            Form::new().rows().field(Field::new(kinds).label("Back up")),
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(form)
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_color(c.destructive).child(error)),
            )
            .child(self.render_runs(cx))
            .into_any_element()
    }
}

impl BackupForm {
    fn fields(&self, mut form: Form, cx: &mut Context<Self>) -> Form {
        let short = |input: &Entity<TextInput>| div().w(px(SHORT)).child(input.clone());
        match self.kind {
            BackupKind::Off => {}
            BackupKind::Hours => {
                form = form.field(
                    Field::new(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(short(&self.hours))
                            .child("hours"),
                    )
                    .label("Every"),
                );
            }
            BackupKind::Daily => {
                form = form.field(Field::new(short(&self.time)).label("At"));
            }
            BackupKind::Weekly => {
                let days = SegmentedControl::new("backup-day")
                    .small()
                    .items(WEEKDAYS.map(|day| ToggleItem::new(day).label(&day[..3])))
                    .value(
                        WEEKDAYS
                            .get(usize::from(self.day))
                            .copied()
                            .unwrap_or("Monday"),
                    )
                    .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                        if let Some(day) = WEEKDAYS.iter().position(|day| *day == value.as_ref()) {
                            this.day = u8::try_from(day).unwrap_or_default();
                            cx.notify();
                        }
                    }));
                form = form
                    .field(Field::new(days).label("On"))
                    .field(Field::new(short(&self.time)).label("At"));
            }
        }
        if self.kind != BackupKind::Off {
            let folder = div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(FOLDER)).child(self.folder.clone()))
                .child(
                    Button::new("backup-folder")
                        .label("Choose…")
                        .icon(IconName::FolderOpen)
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_folder(window, cx);
                        })),
                );
            form = form.field(Field::new(folder).label("Folder")).field(
                Field::new(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(short(&self.keep))
                        .child("newest backups"),
                )
                .label("Keep"),
            );
        }
        form
    }
}
