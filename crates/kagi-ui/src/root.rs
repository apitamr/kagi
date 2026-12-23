/*!
 * Root view: hosts the app content plus window-level layers (dialogs and
 * sheets) and the toast stack.
 */

use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyView, App, Context, Div, FocusHandle, IntoElement,
    KeyBinding, MouseButton, Pixels, Render, Task, Window, actions, div, ease_out_quint,
    prelude::*, px,
};

use crate::{
    components::{Dialog, OnClose, Sheet, SheetSide, Toast, ToastId},
    overlay::Dismiss,
    theme::ActiveTheme,
};

type DialogBuilder = Rc<dyn Fn(Dialog, &mut Window, &mut App) -> Dialog>;
type SheetBuilder = Rc<dyn Fn(Sheet, &mut Window, &mut App) -> Sheet>;

/**
 * What a modal layer shows. Dialogs and sheets share one stack, so a sheet
 * can open a dialog (or the reverse) and Escape closes the top one.
 */
enum LayerBuilder {
    Dialog(DialogBuilder),
    Sheet(SheetBuilder),
}

struct DialogLayer {
    /// Unique per opened layer, so each one plays its enter animation once.
    id: usize,
    build: LayerBuilder,
    focus_handle: FocusHandle,
    restore_focus: Option<FocusHandle>,
    /// What its dialog asked to run when it closes, as last built.
    on_close: RefCell<Option<OnClose>>,
}

actions!(root, [FocusNext, FocusPrev]);

const DIALOG_CONTEXT: &str = "Dialog";
/**
 * Root's own key context. Its Tab bindings need one: GPUI ranks a
 * binding without a context as deep as the focused element, so bound
 * last it would beat every component's own Tab (e.g. the editor's).
 */
const ROOT_CONTEXT: &str = "Root";

const SHEET_ENTER: Duration = Duration::from_millis(300);

/// Upper bound on tab stops visited while looking for one inside a dialog.
const MAX_TAB_STEPS: usize = 1024;

/// At most this many toasts are shown; a new one pushes out the oldest.
pub const MAX_TOASTS: usize = 3;

const TOAST_WIDTH: Pixels = px(356.);

struct ToastEntry {
    id: ToastId,
    toast: Toast,
    /// Changes on every update, so animations restart.
    generation: usize,
    /// The auto-dismiss timer; dropping it cancels the dismissal.
    _dismiss: Option<Task<()>>,
}

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(DIALOG_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(ROOT_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrev, Some(ROOT_CONTEXT)),
    ]);
}

/**
 * Window root. Wrap your top-level view in it so dialogs can be shown:
 *
 * ```ignore
 * cx.open_window(options, |window, cx| {
 *     let app = cx.new(|cx| MyApp::new(window, cx));
 *     cx.new(|cx| Root::new(app, window, cx))
 * })
 * ```
 */
pub struct Root {
    view: AnyView,
    dialogs: Vec<DialogLayer>,
    next_layer_id: usize,
    toasts: Vec<ToastEntry>,
    next_toast_id: usize,
    next_toast_generation: usize,
    focus_handle: FocusHandle,
}

impl Root {
    /// Wraps `view`.
    pub fn new(view: impl Into<AnyView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        /*
         * Keys only reach the root's Tab handler along the focus path, so
         * start focused here unless the app already focused something.
         */
        let focus_handle = cx.focus_handle();
        if window.focused(cx).is_none() {
            window.focus(&focus_handle, cx);
        }
        Self {
            view: view.into(),
            dialogs: Vec::new(),
            next_layer_id: 0,
            toasts: Vec::new(),
            next_toast_id: 0,
            next_toast_generation: 0,
            focus_handle,
        }
    }

    /// Opens a dialog on top of any open ones and focuses it.
    pub fn open_dialog(
        &mut self,
        build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_layer(LayerBuilder::Dialog(Rc::new(build)), window, cx);
    }

    /// Opens a sheet on top of any open layers and focuses it.
    pub fn open_sheet(
        &mut self,
        build: impl Fn(Sheet, &mut Window, &mut App) -> Sheet + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_layer(LayerBuilder::Sheet(Rc::new(build)), window, cx);
    }

    fn push_layer(&mut self, build: LayerBuilder, window: &mut Window, cx: &mut Context<Self>) {
        let focus_handle = cx.focus_handle();
        let restore_focus = window.focused(cx);
        window.focus(&focus_handle, cx);
        let id = self.next_layer_id;
        self.next_layer_id += 1;
        self.dialogs.push(DialogLayer {
            id,
            build,
            focus_handle,
            restore_focus,
            on_close: RefCell::new(None),
        });
        cx.notify();
    }

    /**
     * Closes the top-most layer (dialog or sheet) and restores the
     * previous focus.
     */
    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(layer) = self.dialogs.pop() {
            if let Some(handle) = layer.restore_focus {
                window.focus(&handle, cx);
            }
            if let Some(on_close) = layer.on_close.into_inner() {
                on_close(window, cx);
            }
            cx.notify();
        }
    }

    /**
     * Moves focus to the next (or previous) tab stop. While a dialog is
     * open, focus cycles through the top dialog's tab stops only, so
     * Tab never reaches the content behind it.
     */
    fn cycle_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let step = |window: &mut Window, cx: &mut App| {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
        };
        let Some(layer) = self.dialogs.last() else {
            step(window, cx);
            return;
        };

        /*
         * Tab order wraps around, so stepping reaches the dialog's first
         * (or last) stop after passing the ones behind it. Stop once the
         * walk comes back to its first stop: the dialog has no tab stops.
         */
        let mut first = None;
        for _ in 0..MAX_TAB_STEPS {
            step(window, cx);
            let Some(focused) = window.focused(cx) else {
                break;
            };
            if focused != layer.focus_handle && layer.focus_handle.contains(&focused, window) {
                return;
            }
            if first.as_ref() == Some(&focused) {
                break;
            }
            first.get_or_insert(focused);
        }
        window.focus(&layer.focus_handle, cx);
    }

    /// Number of open layers (dialogs and sheets).
    #[must_use]
    pub fn dialog_count(&self) -> usize {
        self.dialogs.len()
    }

    /**
     * Shows a toast below any others, dismissing the oldest beyond
     * [`MAX_TOASTS`].
     */
    pub fn push_toast(&mut self, toast: Toast, cx: &mut Context<Self>) -> ToastId {
        let id = ToastId(self.next_toast_id);
        self.next_toast_id += 1;
        let entry = self.toast_entry(id, toast, cx);
        self.toasts.push(entry);
        if self.toasts.len() > MAX_TOASTS {
            self.toasts.remove(0);
        }
        cx.notify();
        id
    }

    /**
     * Replaces a shown toast in place and restarts its timer. Returns
     * `false` if it was already dismissed.
     */
    pub fn update_toast(&mut self, id: ToastId, toast: Toast, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.toasts.iter().position(|entry| entry.id == id) else {
            return false;
        };
        self.toasts[ix] = self.toast_entry(id, toast, cx);
        cx.notify();
        true
    }

    /// Removes a toast. No-op if it is already gone.
    pub fn dismiss_toast(&mut self, id: ToastId, cx: &mut Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|entry| entry.id != id);
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    /// The toasts on screen, oldest first.
    pub fn toasts(&self) -> impl Iterator<Item = (ToastId, &Toast)> {
        self.toasts.iter().map(|entry| (entry.id, &entry.toast))
    }

    fn toast_entry(&mut self, id: ToastId, toast: Toast, cx: &mut Context<Self>) -> ToastEntry {
        /*
         * Timers run on the executor's clock, not the animation one, so
         * toasts still go away with reduced motion.
         */
        let dismiss = toast.auto_dismiss().map(|duration| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(duration).await;
                this.update(cx, |root, cx| root.dismiss_toast(id, cx)).ok();
            })
        });
        let generation = self.next_toast_generation;
        self.next_toast_generation += 1;
        ToastEntry {
            id,
            toast,
            generation,
            _dismiss: dismiss,
        }
    }

    fn render_toasts(&self, cx: &App) -> Option<AnyElement> {
        if self.toasts.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .bottom_4()
                .right_4()
                .w(TOAST_WIDTH)
                .flex()
                .flex_col()
                .gap_2()
                .children(
                    self.toasts
                        .iter()
                        .map(|entry| entry.toast.render_card(entry.id, entry.generation, cx)),
                )
                .into_any_element(),
        )
    }
}

impl Root {
    fn render_layer(
        layer: &DialogLayer,
        is_top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let overlay = cx.theme().colors.overlay;
        let viewport = window.viewport_size();
        let (closable, overlay_closable, placement, sheet_size, panel) = match &layer.build {
            LayerBuilder::Dialog(build) => {
                let dialog = build(Dialog::new(), window, cx).fit_within(viewport.width);
                layer.on_close.replace(dialog.on_close.clone());
                (
                    dialog.closable,
                    dialog.overlay_closable,
                    None,
                    None,
                    dialog.render_panel(cx).into_any_element(),
                )
            }
            LayerBuilder::Sheet(build) => {
                let sheet = build(Sheet::new(), window, cx);
                (
                    sheet.closable,
                    sheet.overlay_closable,
                    Some(sheet.side_value()),
                    sheet.extent(),
                    sheet.render_panel(cx).into_any_element(),
                )
            }
        };

        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .map(|this| match placement {
                None => this.items_center().justify_center(),
                Some(SheetSide::Left) => this.justify_start(),
                Some(SheetSide::Right) => this.justify_end(),
                Some(SheetSide::Top) => this.flex_col().justify_start(),
                Some(SheetSide::Bottom) => this.flex_col().justify_end(),
            })
            // Only the top-most layer dims, so stacking stays readable.
            .when(is_top, |this| this.bg(overlay))
            .when(overlay_closable && is_top, |this| {
                this.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
                )
            });
        let container = div()
            .flex()
            // A sheet's wrapper spans its edge so the panel can fill it.
            .map(|this| match placement.map(SheetSide::is_horizontal) {
                Some(true) => this.h_full(),
                Some(false) => this.w_full(),
                None => this,
            })
            .key_context(DIALOG_CONTEXT)
            .track_focus(&layer.focus_handle)
            .when(closable, |this| {
                this.on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                    this.close_dialog(window, cx);
                }))
            })
            // Clicks inside the panel must not reach the backdrop.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(panel);

        let Some(side) = placement else {
            return backdrop.child(container).into_any_element();
        };
        /*
         * Slide in from off-screen: by the sheet's own extent when it is
         * known, otherwise by the whole window along that axis.
         */
        let distance = sheet_size.unwrap_or(if side.is_horizontal() {
            viewport.width
        } else {
            viewport.height
        });
        let enter = || Animation::new(SHEET_ENTER).with_easing(ease_out_quint());
        backdrop
            .child(container.relative().with_animation(
                ("sheet-slide", layer.id),
                enter(),
                move |this, delta| slide(this, side, distance * (1.0 - delta)),
            ))
            .with_animation(("sheet-fade", layer.id), enter(), move |this, delta| {
                if is_top {
                    this.bg(overlay.opacity(delta))
                } else {
                    this
                }
            })
            .into_any_element()
    }
}

/// The rem size of the compact design.
const REM_SIZE: Pixels = px(16.);

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let top = self.dialogs.len().saturating_sub(1);
        let layers: Vec<_> = self
            .dialogs
            .iter()
            .enumerate()
            .map(|(ix, layer)| Self::render_layer(layer, ix == top, window, cx))
            .collect();

        // Rem-based sizes (text, spacing) follow the UI scale.
        window.set_rem_size(REM_SIZE * crate::theme::ui_scale());
        let theme = cx.theme();
        let content = div()
            .relative()
            .size_full()
            .key_context(ROOT_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.cycle_focus(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusPrev, window, cx| {
                this.cycle_focus(false, window, cx);
            }))
            .font_family(theme.font_family.clone())
            .text_size(theme.metrics.font_size)
            .child(self.view.clone())
            .children(layers)
            // Above modal layers: a toast may report on a dialog's action.
            .children(self.render_toasts(cx));
        // The window's frame, where the app draws it (GNOME on Wayland).
        crate::window_frame::framed(content, window, cx)
    }
}

/// Moves a sheet `offset` away from the window, toward the edge it hangs on.
fn slide(container: Div, side: SheetSide, offset: Pixels) -> Div {
    match side {
        SheetSide::Left => container.left(-offset),
        SheetSide::Right => container.left(offset),
        SheetSide::Top => container.top(-offset),
        SheetSide::Bottom => container.top(offset),
    }
}

/// Window-level helpers for the layers hosted by [`Root`].
pub trait WindowExt {
    /**
     * Opens a dialog. No-op (with a debug assertion) if the window root is
     * not a [`Root`].
     */
    fn open_dialog(
        &mut self,
        cx: &mut App,
        build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
    );

    /// Closes the top-most dialog.
    fn close_dialog(&mut self, cx: &mut App);

    /**
     * Opens a sheet. No-op (with a debug assertion) if the window root is
     * not a [`Root`].
     */
    fn open_sheet(
        &mut self,
        cx: &mut App,
        build: impl Fn(Sheet, &mut Window, &mut App) -> Sheet + 'static,
    );

    /**
     * Closes the top-most sheet. Dialogs and sheets share one stack, so
     * this is the same as [`WindowExt::close_dialog`].
     */
    fn close_sheet(&mut self, cx: &mut App);

    /**
     * Shows a toast. Returns `None` (with a debug assertion) if the window
     * root is not a [`Root`].
     */
    fn push_toast(&mut self, cx: &mut App, toast: Toast) -> Option<ToastId>;

    /**
     * Replaces a shown toast, e.g. a loading toast with its result.
     * Returns `false` if it was already dismissed.
     */
    fn update_toast(&mut self, cx: &mut App, id: ToastId, toast: Toast) -> bool;

    /// Removes a toast.
    fn dismiss_toast(&mut self, cx: &mut App, id: ToastId);
}

impl WindowExt for Window {
    fn open_dialog(
        &mut self,
        cx: &mut App,
        build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
    ) {
        let Some(Some(root)) = self.root::<Root>() else {
            debug_assert!(false, "open_dialog requires the window root to be ui::Root");
            return;
        };
        root.update(cx, |root, cx| root.open_dialog(build, self, cx));
    }

    fn close_dialog(&mut self, cx: &mut App) {
        if let Some(Some(root)) = self.root::<Root>() {
            root.update(cx, |root, cx| root.close_dialog(self, cx));
        }
    }

    fn open_sheet(
        &mut self,
        cx: &mut App,
        build: impl Fn(Sheet, &mut Window, &mut App) -> Sheet + 'static,
    ) {
        let Some(Some(root)) = self.root::<Root>() else {
            debug_assert!(false, "open_sheet requires the window root to be ui::Root");
            return;
        };
        root.update(cx, |root, cx| root.open_sheet(build, self, cx));
    }

    fn close_sheet(&mut self, cx: &mut App) {
        self.close_dialog(cx);
    }

    fn push_toast(&mut self, cx: &mut App, toast: Toast) -> Option<ToastId> {
        let Some(Some(root)) = self.root::<Root>() else {
            debug_assert!(false, "push_toast requires the window root to be ui::Root");
            return None;
        };
        Some(root.update(cx, |root, cx| root.push_toast(toast, cx)))
    }

    fn update_toast(&mut self, cx: &mut App, id: ToastId, toast: Toast) -> bool {
        self.root::<Root>()
            .flatten()
            .is_some_and(|root| root.update(cx, |root, cx| root.update_toast(id, toast, cx)))
    }

    fn dismiss_toast(&mut self, cx: &mut App, id: ToastId) {
        if let Some(Some(root)) = self.root::<Root>() {
            root.update(cx, |root, cx| root.dismiss_toast(id, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Modifiers, Render, TestAppContext, Window, div, point, px};

    use super::*;

    struct Empty;
    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    fn count(root: &gpui::Entity<Root>, cx: &mut gpui::VisualTestContext) -> usize {
        root.read_with(cx, |root, _| root.dialog_count())
    }

    /**
     * Lets enter animations finish and paints their final frame. GPUI
     * animations run on the wall clock, not the test scheduler's.
     */
    fn settle(cx: &mut gpui::VisualTestContext) {
        std::thread::sleep(SHEET_ENTER + Duration::from_millis(50));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_dialog_wider_than_the_window_fits_in_it(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });
        cx.update(|window, cx| window.open_dialog(cx, |d, _, _| d.width(px(100_000.))));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let viewport = cx.update(|window, _| window.viewport_size());
        let panel = cx.debug_bounds("dialog-panel").expect("the dialog shows");
        assert!(
            panel.size.width <= viewport.width - px(32.),
            "{panel:?} in {viewport:?}"
        );
        assert!(panel.origin.x >= px(16.), "centred, a margin each side");
    }

    #[gpui::test]
    fn escape_and_backdrop_close_dialogs(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });

        cx.update(|window, cx| window.open_dialog(cx, |d, _, _| d.title("One")));
        cx.update(|window, cx| window.open_dialog(cx, |d, _, _| d.title("Two")));
        cx.run_until_parked();
        assert_eq!(count(&root, cx), 2);

        cx.simulate_keystrokes("escape");
        assert_eq!(count(&root, cx), 1, "escape closes only the top dialog");

        // Top-left corner is backdrop, far from the centered panel.
        cx.simulate_click(point(px(2.), px(2.)), Modifiers::default());
        assert_eq!(count(&root, cx), 0);
    }

    struct TwoButtons;
    impl Render for TwoButtons {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(crate::Button::new("behind-a").label("A"))
                .child(crate::Button::new("behind-b").label("B"))
        }
    }

    #[gpui::test]
    fn tab_stays_inside_the_open_dialog(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| TwoButtons);
            Root::new(content, window, cx)
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| assert!(window.focused(cx).is_some()));

        cx.update(|window, cx| {
            window.open_dialog(cx, |d, _, _| {
                d.title("Trap")
                    .footer(crate::Button::new("cancel").label("Cancel"))
                    .footer(crate::Button::new("ok").label("OK"))
            });
        });
        cx.run_until_parked();

        let in_dialog = |cx: &mut gpui::VisualTestContext| {
            let handle = root.read_with(cx, |root, _| root.dialogs[0].focus_handle.clone());
            cx.update(|window, cx| {
                let focused = window.focused(cx).expect("something is focused");
                focused != handle && handle.contains(&focused, window)
            })
        };
        let mut seen: Vec<gpui::FocusHandle> = Vec::new();
        for key in [
            "tab",
            "tab",
            "tab",
            "tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
        ] {
            cx.simulate_keystrokes(key);
            assert!(in_dialog(cx), "{key} left the dialog");
            let focused = cx.update(|window, cx| window.focused(cx)).unwrap();
            if !seen.contains(&focused) {
                seen.push(focused);
            }
        }
        // Cancel, OK and the close button.
        assert_eq!(seen.len(), 3);
    }

    #[gpui::test]
    fn a_dialog_hears_it_closed_however_it_did(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });
        let closed = Rc::new(std::cell::Cell::new(0));
        let open = |cx: &mut gpui::VisualTestContext| {
            let closed = closed.clone();
            cx.update(|window, cx| {
                window.open_dialog(cx, move |d, _, _| {
                    let closed = closed.clone();
                    d.on_close(move |_, _| closed.set(closed.get() + 1))
                });
            });
            cx.run_until_parked();
        };
        open(cx);
        cx.simulate_keystrokes("escape");
        assert_eq!(closed.get(), 1, "Escape");
        open(cx);
        cx.simulate_click(point(px(2.), px(2.)), Modifiers::default());
        assert_eq!(closed.get(), 2, "the backdrop");
        open(cx);
        cx.update(super::WindowExt::close_dialog);
        assert_eq!(closed.get(), 3, "closed by its caller");
    }

    #[gpui::test]
    fn non_closable_dialog_ignores_escape_and_backdrop(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });
        cx.update(|window, cx| {
            window.open_dialog(cx, |d, _, _| d.closable(false).overlay_closable(false));
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("escape");
        cx.simulate_click(point(px(2.), px(2.)), Modifiers::default());
        assert_eq!(count(&root, cx), 1);

        cx.update(super::WindowExt::close_dialog);
        assert_eq!(count(&root, cx), 0);
    }

    #[gpui::test]
    fn sheet_slides_in_from_its_edge(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });
        let width = cx.update(|window, _| window.viewport_size().width);
        cx.update(|window, cx| {
            window.open_sheet(cx, |s, _, _| s.side(crate::SheetSide::Right).size(px(200.)));
        });
        cx.run_until_parked();

        // First frame: still (almost) entirely past the right edge.
        let start = cx.debug_bounds("sheet").expect("sheet rendered");
        assert!(
            start.left() > width - px(20.),
            "starts off-screen: {start:?}"
        );

        settle(cx);
        let end = cx.debug_bounds("sheet").expect("sheet rendered");
        assert_eq!(end.right(), width, "ends flush with the edge");
        assert_eq!(end.size.width, px(200.));
    }

    #[gpui::test]
    fn sheet_hugs_its_edge_and_closes_like_a_dialog(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });
        let size = cx.update(|window, _| window.viewport_size());

        cx.update(|window, cx| {
            window.open_sheet(cx, |s, _, _| {
                s.side(crate::SheetSide::Right)
                    .size(px(200.))
                    .title("Sheet")
            });
        });
        cx.run_until_parked();
        settle(cx);
        assert_eq!(count(&root, cx), 1);

        cx.simulate_click(
            point(size.width - px(20.), size.height / 2.),
            Modifiers::default(),
        );
        assert_eq!(count(&root, cx), 1, "click inside the sheet closed it");
        cx.simulate_click(point(px(20.), size.height / 2.), Modifiers::default());
        assert_eq!(count(&root, cx), 0);

        // Sheets and dialogs share a stack: Escape closes the top one first.
        cx.update(|window, cx| {
            window.open_sheet(cx, |s, _, _| s.side(crate::SheetSide::Bottom));
            window.open_dialog(cx, |d, _, _| d.title("On top"));
        });
        cx.run_until_parked();
        assert_eq!(count(&root, cx), 2);
        cx.simulate_keystrokes("escape");
        let sheet_left = root.read_with(cx, |root, _| {
            root.dialogs.len() == 1 && matches!(root.dialogs[0].build, LayerBuilder::Sheet(_))
        });
        assert!(sheet_left, "escape should close the dialog, not the sheet");
        cx.simulate_keystrokes("escape");
        assert_eq!(count(&root, cx), 0);
    }

    fn toast_titles(root: &gpui::Entity<Root>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        root.read_with(cx, |root, _| {
            root.toasts().map(|(_, t)| t.title().to_string()).collect()
        })
    }

    #[gpui::test]
    fn toasts_dismiss_themselves_and_cap_the_stack(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });

        cx.update(|window, cx| {
            window.push_toast(cx, Toast::new("short").duration(Duration::from_secs(1)));
            window.push_toast(cx, Toast::new("sticky").persistent());
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("toast-0").is_some(), "toast is painted");
        assert_eq!(toast_titles(&root, cx), ["short", "sticky"]);

        cx.executor().advance_clock(Duration::from_millis(1100));
        cx.run_until_parked();
        assert_eq!(toast_titles(&root, cx), ["sticky"], "timed toast is gone");

        cx.update(|window, cx| {
            for title in ["a", "b", "c"] {
                window.push_toast(cx, Toast::new(title));
            }
        });
        assert_eq!(
            toast_titles(&root, cx),
            ["a", "b", "c"],
            "oldest pushed out"
        );
    }

    #[gpui::test]
    fn toast_close_and_action_buttons(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};

        cx.update(crate::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Empty);
            Root::new(content, window, cx)
        });
        let undone = Rc::new(Cell::new(false));
        let id = cx
            .update(|window, cx| {
                let undone = undone.clone();
                window.push_toast(
                    cx,
                    Toast::new("Deleted")
                        .persistent()
                        .action("Undo", move |_, _| undone.set(true)),
                )
            })
            .expect("root is ui::Root");
        cx.run_until_parked();

        let replaced = cx.update(|window, cx| {
            let undone = undone.clone();
            window.update_toast(
                cx,
                id,
                Toast::new("Deleted 2 files")
                    .persistent()
                    .action("Undo", move |_, _| undone.set(true)),
            )
        });
        assert!(replaced);
        cx.run_until_parked();
        assert_eq!(toast_titles(&root, cx), ["Deleted 2 files"]);

        let card = cx.debug_bounds("toast-0").expect("toast rendered");
        let action = cx.debug_bounds("toast-0-action").expect("action rendered");
        let button = point(action.left() + px(8.), action.bottom() - px(8.));
        assert!(card.contains(&button));
        cx.simulate_click(button, Modifiers::default());
        assert!(undone.get(), "action ran");
        assert!(toast_titles(&root, cx).is_empty(), "action dismisses");

        cx.update(|window, cx| window.push_toast(cx, Toast::new("Closable").persistent()));
        cx.run_until_parked();
        let close = cx.debug_bounds("toast-1-close").expect("close rendered");
        cx.simulate_click(close.center(), Modifiers::default());
        assert!(toast_titles(&root, cx).is_empty(), "close button dismisses");
        assert!(!cx.update(|window, cx| window.update_toast(cx, id, Toast::new("late"))));
    }
}
