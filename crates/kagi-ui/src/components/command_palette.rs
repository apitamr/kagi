//! Command palette: search a list of commands and run one, usually in a dialog via [`CommandPalette::open`].

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyBinding, Pixels, Render, ScrollHandle, SharedString, Subscription, Window, actions, div,
    prelude::*, px,
};

use crate::{
    components::{InputEvent, Kbd, TextInput},
    icon::{Icon, IconName},
    overlay::{Confirm, SelectNext, SelectPrev, step},
    root::WindowExt as _,
    styled::{DISABLED_OPACITY, ScrollContainExt as _, Sizable as _},
    theme::{ActiveTheme, Radius, Size},
};

actions!(
    command_palette,
    [
        /// Leaves the current page (Escape); closes the palette on the first.
        Back,
        /// Leaves the current page when the search is empty (Backspace).
        BackIfEmpty
    ]
);

const KEY_CONTEXT: &str = "CommandPalette";
const PLACEHOLDER: &str = "Type a command or search…";
const DIALOG_WIDTH: Pixels = px(560.);
/// The list keeps it by default, so the dialog doesn't jump while typing.
const LIST_HEIGHT: Pixels = px(300.);
const ROW_HEIGHT: Pixels = px(32.);

pub(crate) fn init(cx: &mut App) {
    /*
     * The search field binds up/down/enter itself. These bindings match at
     * the same depth and are registered after `input::init`, so they win.
     */
    for ctx in [KEY_CONTEXT, "CommandPalette > TextInput"] {
        cx.bind_keys([
            KeyBinding::new("down", SelectNext, Some(ctx)),
            KeyBinding::new("up", SelectPrev, Some(ctx)),
            KeyBinding::new("ctrl-n", SelectNext, Some(ctx)),
            KeyBinding::new("ctrl-p", SelectPrev, Some(ctx)),
            KeyBinding::new("enter", Confirm, Some(ctx)),
            /*
             * Both propagate when there is no page to leave, so Escape still
             * closes the dialog and Backspace still deletes text.
             */
            KeyBinding::new("escape", Back, Some(ctx)),
            KeyBinding::new("backspace", BackIfEmpty, Some(ctx)),
        ]);
    }
}

/// One entry of a [`CommandPalette`].
#[derive(Debug, Clone)]
pub struct Command {
    id: SharedString,
    label: SharedString,
    group: Option<SharedString>,
    description: Option<SharedString>,
    keywords: Vec<SharedString>,
    shortcut: Option<SharedString>,
    icon: Option<IconName>,
    disabled: bool,
    subcommands: Vec<Command>,
    argument: Option<SharedString>,
}

impl Command {
    /**
     * Creates a command. `id` identifies it in [`CommandPaletteEvent::Run`];
     * `label` is what the user sees.
     */
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            group: None,
            description: None,
            keywords: Vec::new(),
            shortcut: None,
            icon: None,
            disabled: false,
            subcommands: Vec::new(),
            argument: None,
        }
    }

    /**
     * Heading the command is listed under. Commands of one group are
     * shown together, in the order of their best match.
     */
    #[must_use]
    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Muted text after the label; also searched.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Extra words the built-in filter matches, not shown.
    #[must_use]
    pub fn keywords(mut self, keywords: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.keywords.extend(keywords.into_iter().map(Into::into));
        self
    }

    /// Trailing shortcut hint (display only), e.g. `"⌘D"`.
    #[must_use]
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Leading icon.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Greys the command out; it can't be highlighted or run.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /**
     * Makes this command open a page listing `commands` instead of
     * running. Nest as deep as needed; Escape, or Backspace in an empty
     * search, goes back a page. Ids should be unique across all pages.
     */
    #[must_use]
    pub fn subcommands(mut self, commands: impl IntoIterator<Item = Command>) -> Self {
        self.subcommands.extend(commands);
        self
    }

    /**
     * Makes this command ask for a line of text first: choosing it turns
     * the search field into a field for the argument, showing
     * `placeholder`. Enter emits [`CommandPaletteEvent::Submit`] with the
     * trimmed text (never empty). Ignored if the command has subcommands.
     */
    #[must_use]
    pub fn argument(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.argument = Some(placeholder.into());
        self
    }

    /// The id passed to [`CommandPaletteEvent::Run`].
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The visible label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// The group heading, if any.
    pub fn group_name(&self) -> Option<&SharedString> {
        self.group.as_ref()
    }

    /// Whether the command can't be run.
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// The optional description.
    pub fn description_text(&self) -> Option<&SharedString> {
        self.description.as_ref()
    }

    /// The commands of the page this command opens.
    pub fn subcommand_list(&self) -> &[Command] {
        &self.subcommands
    }

    /// The argument's placeholder, if the command takes one.
    pub fn argument_placeholder(&self) -> Option<&SharedString> {
        self.argument
            .as_ref()
            .filter(|_| self.subcommands.is_empty())
    }

    fn opens_page(&self) -> bool {
        !self.subcommands.is_empty() || self.argument.is_some()
    }
}

/// Indices of `commands` matching `query`, best first; an empty query matches everything.
fn command_matches(commands: &[Command], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..commands.len()).collect();
    }
    let mut ranked: Vec<(u8, usize)> = commands
        .iter()
        .enumerate()
        .filter_map(|(ix, command)| {
            let label = command.label.to_lowercase();
            let tier = if label.starts_with(&query) {
                0
            } else if label
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word.starts_with(&query))
            {
                1
            } else if label.contains(&query) {
                2
            } else if command
                .keywords
                .iter()
                .chain(&command.description)
                .chain(&command.group)
                .any(|text| text.to_lowercase().contains(&query))
            {
                3
            } else {
                return None;
            };
            Some((tier, ix))
        })
        .collect();
    // Stable: equal tiers keep the caller's order.
    ranked.sort_by_key(|&(tier, _)| tier);
    ranked.into_iter().map(|(_, ix)| ix).collect()
}

/// Makes each group's commands adjacent, groups in the order of their best command.
fn group_together(commands: &[Command], order: &[usize]) -> Vec<usize> {
    let mut groups: Vec<Option<&SharedString>> = Vec::new();
    for &ix in order {
        let group = commands[ix].group.as_ref();
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    groups
        .into_iter()
        .flat_map(|group| {
            order
                .iter()
                .copied()
                .filter(move |&ix| commands[ix].group.as_ref() == group)
        })
        .collect()
}

/// `grouped` keeping at most `max` per group, and how many each group lost.
fn cap_groups(
    commands: &[Command],
    grouped: &[usize],
    max: usize,
) -> (Vec<usize>, Vec<(Option<SharedString>, usize)>) {
    let mut kept = Vec::with_capacity(grouped.len().min(max * 4));
    let mut hidden: Vec<(Option<SharedString>, usize)> = Vec::new();
    let mut in_group = 0;
    for (pos, &ix) in grouped.iter().enumerate() {
        let group = commands[ix].group.as_ref();
        if pos == 0 || commands[grouped[pos - 1]].group.as_ref() != group {
            in_group = 0;
        }
        in_group += 1;
        if in_group <= max {
            kept.push(ix);
        } else {
            match hidden.last_mut() {
                Some((last, n)) if last.as_ref() == group => *n += 1,
                _ => hidden.push((group.cloned(), 1)),
            }
        }
    }
    (kept, hidden)
}

/// Emitted by [`CommandPalette`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandPaletteEvent {
    /**
     * A command was chosen (Enter or a click). Carries its id. Commands
     * with subcommands or an argument never emit this.
     */
    Run(SharedString),
    /// A command taking an [argument](Command::argument) was submitted.
    Submit {
        /// The command's id.
        id: SharedString,
        /// The text typed, trimmed and not empty.
        argument: SharedString,
    },
}

/// A searchable list of commands. Stateful: create with `cx.new`, subscribe
/// to [`CommandPaletteEvent`], and show it with [`Self::open`] (a dialog) or
/// as a child anywhere.
///
/// The filter matches labels, keywords and descriptions, on the current page
/// only. A command with [subcommands](Command::subcommands) opens a page of
/// them; one with an [argument](Command::argument) asks for text. The pages
/// entered show as a breadcrumb before the search field.
///
/// ```ignore
/// let palette = cx.new(|cx| {
///     CommandPalette::new(window, cx).commands([
///         Command::new("save", "Save file").group("File").shortcut("⌘S"),
///         Command::new("theme", "Toggle theme").group("View"),
///     ])
/// });
/// cx.subscribe(&palette, |this, _, event: &CommandPaletteEvent, cx| {
///     if let CommandPaletteEvent::Run(id) = event { /* ... */ }
/// })
/// .detach();
/// // On ⌘K:
/// CommandPalette::open(&palette, window, cx);
/// ```
pub struct CommandPalette {
    input: Entity<TextInput>,
    commands: Vec<Command>,
    empty_text: SharedString,
    placeholder: SharedString,
    list_height: Pixels,
    fit_list: bool,
    /// A position in the visible commands; `None` highlights the first enabled one.
    highlighted: Option<usize>,
    scroll: ScrollHandle,
    /// Set by [`Self::open`]: running a command closes the dialog.
    in_dialog: bool,
    max_per_group: Option<usize>,
    /// Pages entered: each an index into the previous page's commands (the first into `commands`).
    path: Vec<usize>,
    /// The search text of each page left behind, restored on the way back.
    queries: Vec<SharedString>,
    _subscription: Subscription,
}

impl EventEmitter<CommandPaletteEvent> for CommandPalette {}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl CommandPalette {
    /// Creates an empty palette.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder(PLACEHOLDER)
                .prefix_icon(IconName::Search)
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change(_) = event {
                // A new query means a new list: highlight its first row.
                this.highlighted = None;
                this.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        Self {
            input,
            commands: Vec::new(),
            empty_text: "No commands found.".into(),
            placeholder: PLACEHOLDER.into(),
            list_height: LIST_HEIGHT,
            fit_list: false,
            highlighted: None,
            scroll: ScrollHandle::new(),
            in_dialog: false,
            max_per_group: None,
            path: Vec::new(),
            queries: Vec::new(),
            _subscription: subscription,
        }
    }

    /// Adds commands.
    #[must_use]
    pub fn commands(mut self, commands: impl IntoIterator<Item = Command>) -> Self {
        self.commands.extend(commands);
        self
    }

    /**
     * The search field's placeholder on the first page (default "Type a
     * command or search…"), for a palette that lists something else:
     * columns, files.
     */
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Shown when nothing matches (default "No commands found.").
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /**
     * Height of the command list (default 300px). With
     * [`Self::fit_list`] it is the maximum instead.
     */
    #[must_use]
    pub fn list_height(mut self, height: Pixels) -> Self {
        self.list_height = height;
        self
    }

    /**
     * Shrinks the list to its content, up to [`Self::list_height`]. Suits
     * short command sets; the dialog then resizes as the filter narrows.
     */
    #[must_use]
    pub fn fit_list(mut self, fit: bool) -> Self {
        self.fit_list = fit;
        self
    }

    /**
     * Lists at most `n` commands per group, the best matches, with a line
     * saying how many more typing would find. For long lists (every table
     * of a database): the rows are drawn without virtualizing.
     */
    #[must_use]
    pub fn max_per_group(mut self, n: usize) -> Self {
        self.max_per_group = Some(n.max(1));
        self
    }

    /**
     * Replaces every command, e.g. when their labels depend on app state.
     * Returns to the first page.
     */
    pub fn set_commands(&mut self, commands: Vec<Command>, cx: &mut Context<Self>) {
        self.commands = commands;
        self.highlighted = None;
        if !self.path.is_empty() {
            self.path.clear();
            self.queries.clear();
            self.sync_placeholder(cx);
        }
        cx.notify();
    }

    /// The current search text.
    pub fn query(&self, cx: &App) -> SharedString {
        self.input.read(cx).text().clone()
    }

    /// Labels of the pages entered, outermost first (empty on the first page).
    pub fn breadcrumb(&self) -> Vec<SharedString> {
        self.trail().map(|command| command.label.clone()).collect()
    }

    /// Clears the search and the highlight, and returns to the first page.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text("", cx));
        self.path.clear();
        self.queries.clear();
        self.sync_placeholder(cx);
        self.highlighted = None;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    /**
     * Opens `palette` in a dialog with an empty search, focused. Running a
     * command closes the dialog before [`CommandPaletteEvent::Run`] is
     * emitted; Escape or a click outside closes it without running one.
     */
    pub fn open(palette: &Entity<Self>, window: &mut Window, cx: &mut App) {
        palette.update(cx, |palette, cx| {
            palette.reset(cx);
            palette.in_dialog = true;
        });
        let content = palette.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .flush(true)
                .width(DIALOG_WIDTH)
                .child(content.clone())
        });
        let focus = palette.focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// The commands whose pages were entered, outermost first.
    fn trail(&self) -> impl Iterator<Item = &Command> {
        let mut page = self.commands.as_slice();
        self.path.iter().map(move |&ix| {
            let command = &page[ix];
            page = &command.subcommands;
            command
        })
    }

    fn argument_command(&self) -> Option<&Command> {
        self.trail()
            .last()
            .filter(|command| command.argument_placeholder().is_some())
    }

    /// The commands listed on the current page (empty while typing an argument).
    fn page(&self) -> &[Command] {
        self.trail()
            .last()
            .map_or(self.commands.as_slice(), |command| &command.subcommands)
    }

    fn sync_placeholder(&mut self, cx: &mut Context<Self>) {
        let placeholder = match self.trail().last() {
            None => self.placeholder.clone(),
            Some(command) => command
                .argument_placeholder()
                .cloned()
                .unwrap_or_else(|| format!("Search {}…", command.label.to_lowercase()).into()),
        };
        self.input
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
    }

    /// Focuses the search field too: a click on the row may have come from outside it.
    fn enter(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query(cx);
        self.queries.push(query);
        self.path.push(ix);
        self.input.update(cx, |input, cx| input.set_text("", cx));
        self.sync_placeholder(cx);
        self.highlighted = None;
        self.scroll.scroll_to_item(0);
        let focus = self.input.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Returns `false` on the first page.
    fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(entered) = self.path.pop() else {
            return false;
        };
        let query = self.queries.pop().unwrap_or_default();
        self.input.update(cx, |input, cx| input.set_text(query, cx));
        self.sync_placeholder(cx);
        let visible = self.visible(cx);
        self.highlighted = visible.iter().position(|&ix| ix == entered);
        if let Some(pos) = self.highlighted {
            let hidden = self.hidden(cx);
            self.scroll
                .scroll_to_item(child_index(self.page(), &visible, &hidden, pos));
        }
        cx.notify();
        true
    }

    fn back(&mut self, _: &Back, _: &mut Window, cx: &mut Context<Self>) {
        if !self.leave(cx) {
            cx.propagate();
        }
    }

    fn back_if_empty(&mut self, _: &BackIfEmpty, _: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).text().is_empty() || !self.leave(cx) {
            cx.propagate();
        }
    }

    /// Indices into the current page in display order.
    fn visible(&self, cx: &App) -> Vec<usize> {
        if self.argument_command().is_some() {
            return Vec::new();
        }
        let page = self.page();
        let order = command_matches(page, self.input.read(cx).text());
        let grouped = group_together(page, &order);
        match self.max_per_group {
            Some(max) => cap_groups(page, &grouped, max).0,
            None => grouped,
        }
    }

    /// How many matches each group over [`Self::max_per_group`] leaves out.
    fn hidden(&self, cx: &App) -> Vec<(Option<SharedString>, usize)> {
        let Some(max) = self
            .max_per_group
            .filter(|_| self.argument_command().is_none())
        else {
            return Vec::new();
        };
        let page = self.page();
        let order = command_matches(page, self.input.read(cx).text());
        cap_groups(page, &group_together(page, &order), max).1
    }

    /// Positions (into `visible`) that can be highlighted.
    fn selectable(&self, visible: &[usize]) -> Vec<usize> {
        let page = self.page();
        visible
            .iter()
            .enumerate()
            .filter(|&(_, &ix)| !page[ix].disabled)
            .map(|(pos, _)| pos)
            .collect()
    }

    fn current(&self, selectable: &[usize]) -> Option<usize> {
        self.highlighted
            .filter(|pos| selectable.contains(pos))
            .or_else(|| selectable.first().copied())
    }

    fn move_highlight(&mut self, forward: bool, cx: &mut Context<Self>) {
        let visible = self.visible(cx);
        let selectable = self.selectable(&visible);
        self.highlighted = step(self.current(&selectable), &selectable, forward);
        if let Some(pos) = self.highlighted {
            // Headings and "more" lines are children of the list too.
            let hidden = self.hidden(cx);
            self.scroll
                .scroll_to_item(child_index(self.page(), &visible, &hidden, pos));
        }
        cx.notify();
    }

    fn run(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let command = &self.page()[ix];
        if command.disabled {
            return;
        }
        if command.opens_page() {
            self.enter(ix, window, cx);
            return;
        }
        let event = CommandPaletteEvent::Run(command.id.clone());
        self.finish(event, window, cx);
    }

    fn finish(&mut self, event: CommandPaletteEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(event);
        if std::mem::take(&mut self.in_dialog) {
            /*
             * The dialog may hold the palette's last handle, and GPUI drops
             * released entities' subscriptions before delivering queued
             * events. Keep it alive until after the event above is delivered
             * (effects run in order). Handlers still see the dialog closed.
             */
            let this = cx.entity();
            cx.defer(move |_| drop(this));
            window.close_dialog(cx);
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(command) = self.argument_command() {
            let argument = self.input.read(cx).text().trim();
            if !argument.is_empty() {
                let event = CommandPaletteEvent::Submit {
                    id: command.id.clone(),
                    argument: SharedString::from(argument.to_string()),
                };
                self.finish(event, window, cx);
            }
            return;
        }
        let visible = self.visible(cx);
        let selectable = self.selectable(&visible);
        if let Some(pos) = self.current(&selectable) {
            self.run(visible[pos], window, cx);
        }
    }

    fn render_row(
        &self,
        pos: usize,
        ix: usize,
        highlighted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let command = &self.page()[ix];
        let theme = cx.theme();
        let c = theme.colors;
        let font_size_sm = theme.metrics.font_size_sm;
        let fg = if highlighted {
            c.accent_foreground
        } else {
            c.popover_foreground
        };
        let muted = if highlighted {
            c.accent_foreground
        } else {
            c.muted_foreground
        };
        div()
            .id(pos)
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(ROW_HEIGHT)
            .px_2()
            .rounded(theme.radius(Radius::Sm))
            .text_color(fg)
            .when(highlighted, |this| this.bg(c.element_selected))
            .when(command.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!command.disabled, |this| {
                this.cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.highlighted != Some(pos) {
                            this.highlighted = Some(pos);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.run(ix, window, cx)))
            })
            .children(
                command
                    .icon
                    .map(|icon| Icon::new(icon).with_size(Size::Small).color(muted)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap_2()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(div().flex_none().child(command.label.clone()))
                    .children(command.description.clone().map(|description| {
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_size(font_size_sm)
                            .text_color(muted)
                            .child(description)
                    })),
            )
            .children(command.shortcut.clone().map(Kbd::new))
            .when(command.opens_page(), |this| {
                this.child(
                    Icon::new(IconName::ChevronRight)
                        .with_size(Size::Small)
                        .color(muted),
                )
            })
            .into_any_element()
    }

    fn render_argument_prompt(&self, command: &Command, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(ROW_HEIGHT)
            .px_2()
            .children(command.icon.map(|icon| {
                Icon::new(icon)
                    .with_size(Size::Small)
                    .color(c.muted_foreground)
            }))
            .child(command.label.clone())
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(theme.metrics.font_size_sm)
                    .text_color(c.muted_foreground)
                    .child(
                        command
                            .description
                            .clone()
                            .unwrap_or_else(|| "Type a value, then press enter".into()),
                    ),
            )
    }

    fn render_breadcrumb(&self, cx: &App) -> Option<impl IntoElement> {
        if self.path.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let c = theme.colors;
        let radius = theme.radius(Radius::Sm);
        let font_size = theme.metrics.font_size_sm;
        Some(
            div()
                .debug_selector(|| "command-breadcrumb".into())
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .children(self.trail().map(|command| {
                    div()
                        .flex_none()
                        .px_1p5()
                        .py_0p5()
                        .rounded(radius)
                        .bg(c.secondary)
                        .text_color(c.secondary_foreground)
                        .text_size(font_size)
                        .whitespace_nowrap()
                        .child(command.label.clone())
                })),
        )
    }

    fn render_footer(&self, cx: &App) -> impl IntoElement {
        let nested = !self.path.is_empty();
        let typing_argument = self.argument_command().is_some();
        let theme = cx.theme();
        let c = theme.colors;
        let hint = |keys: &'static str, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Kbd::new(keys))
                .child(label)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap_3()
            .px_3()
            .py_1p5()
            .border_t_1()
            .border_color(c.border)
            .text_size(theme.metrics.font_size_sm)
            .text_color(c.muted_foreground)
            .when(!typing_argument, |this| this.child(hint("↑↓", "navigate")))
            .child(hint("↵", if typing_argument { "submit" } else { "run" }))
            .child(hint("esc", if nested { "back" } else { "close" }))
    }
}

/**
 * Child index in the list of the command at `pos`, counting group headings
 * and the "more" lines after groups the cap shortened (`hidden`).
 */
fn child_index(
    commands: &[Command],
    visible: &[usize],
    hidden: &[(Option<SharedString>, usize)],
    pos: usize,
) -> usize {
    let headings = visible[..=pos]
        .iter()
        .enumerate()
        .filter(|&(p, &ix)| {
            commands[ix].group.is_some()
                && (p == 0 || commands[visible[p - 1]].group != commands[ix].group)
        })
        .count();
    let more_lines = visible[..pos]
        .iter()
        .enumerate()
        .filter(|&(p, &ix)| {
            let group = commands[ix].group.as_ref();
            commands[visible[p + 1]].group.as_ref() != group
                && hidden.iter().any(|(g, _)| g.as_ref() == group)
        })
        .count();
    pos + headings + more_lines
}

impl CommandPalette {
    fn render_rows(
        &self,
        visible: &[usize],
        hidden: &[(Option<SharedString>, usize)],
        highlighted: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let page = self.page();
        let theme = cx.theme();
        let c = theme.colors;
        let font_size_sm = theme.metrics.font_size_sm;
        let mut children: Vec<AnyElement> = Vec::with_capacity(visible.len() + 4);
        let mut group: Option<&SharedString> = None;
        for (pos, &ix) in visible.iter().enumerate() {
            let command_group = page[ix].group.as_ref();
            if command_group.is_some() && (pos == 0 || command_group != group) {
                children.push(
                    div()
                        .flex_none()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_size(font_size_sm)
                        .text_color(c.muted_foreground)
                        .children(command_group.cloned())
                        .into_any_element(),
                );
            }
            group = command_group;
            children.push(self.render_row(pos, ix, highlighted == Some(pos), cx));
            let last_of_group = visible
                .get(pos + 1)
                .is_none_or(|next| page[*next].group.as_ref() != command_group);
            if last_of_group
                && let Some((_, more)) = hidden.iter().find(|(g, _)| g.as_ref() == command_group)
            {
                children.push(
                    div()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .text_size(font_size_sm)
                        .text_color(c.muted_foreground)
                        .child(format!("{more} more \u{2014} type to narrow"))
                        .into_any_element(),
                );
            }
        }

        children
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible(cx);
        let hidden = self.hidden(cx);
        let selectable = self.selectable(&visible);
        let highlighted = self.current(&selectable);
        let children = self.render_rows(&visible, &hidden, highlighted, cx);
        let c = cx.theme().colors;
        let argument = self
            .argument_command()
            .map(|command| self.render_argument_prompt(command, cx));
        let empty = (visible.is_empty() && argument.is_none()).then(|| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .py_6()
                .text_color(c.muted_foreground)
                .child(self.empty_text.clone())
        });

        div()
            .key_context(KEY_CONTEXT)
            .w_full()
            .flex()
            .flex_col()
            .bg(c.popover)
            .text_color(c.popover_foreground)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_highlight(true, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.move_highlight(false, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(Self::back_if_empty))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(c.border)
                    .children(self.render_breadcrumb(cx))
                    .child(div().flex_1().min_w_0().child(self.input.clone())),
            )
            .child(
                div()
                    .id("commands")
                    .debug_selector(|| "command-list".into())
                    .flex()
                    .flex_col()
                    .map(|this| {
                        if self.fit_list {
                            this.max_h(self.list_height)
                        } else {
                            this.h(self.list_height)
                        }
                    })
                    .p_1()
                    .overflow_y_scroll()
                    .contain_scroll(&self.scroll)
                    .children(children)
                    .children(argument)
                    .children(empty),
            )
            .child(self.render_footer(cx))
    }
}

#[cfg(test)]
mod tests;
