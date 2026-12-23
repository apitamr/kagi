//! Title bar: a custom-drawn window header that replaces the native one.
//!
//! Open the window with [`title_bar_window_options`] to pair it with a
//! [`TitleBar`]:
//!
//! ```ignore
//! cx.open_window(
//!     WindowOptions {
//!         window_bounds: Some(bounds),
//!         ..ui::title_bar_window_options("My app")
//!     },
//!     |window, cx| /* root view whose top row is a TitleBar */,
//! )
//! ```
//!
//! - macOS: the native bar becomes transparent and the traffic lights are
//!   drawn inside the `TitleBar`.
//! - Windows: the native caption is hidden and the bar draws Windows-style
//!   buttons. They are window control areas, so the system handles them
//!   (and Windows 11 snap layouts appear over maximize).
//! - Linux: with client-side decorations the bar draws GNOME-style buttons
//!   in the desktop's button layout. With server-side decorations the
//!   system bar stays, and `TitleBar` is a plain header row.
//!
//! The whole bar is a drag area, and on Windows the system takes it for the
//! caption, so a click there never reaches the app. Wrap the controls you
//! put in it in an element that `.occlude()`s: its hitbox then hides the
//! bar's, and its clicks stay clicks. A disabled button has no click
//! handler to stop them otherwise.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Decorations, Hsla, IntoElement, MouseButton, ParentElement, Pixels,
    SharedString, StyleRefinement, TitlebarOptions, Window, WindowButton, WindowControlArea,
    WindowDecorations, WindowOptions, div, prelude::*, px,
};
use smallvec::SmallVec;

use crate::{
    Icon, IconName,
    theme::{ActiveTheme, Radius},
};

/// Height of the title bar row.
pub const TITLE_BAR_HEIGHT: Pixels = px(36.);

/**
 * The room a macOS title bar keeps for the traffic lights, which start at x=12 and span ~58px, so 84px leaves a ~14px
 * gap before the content.
 */
pub const TRAFFIC_LIGHT_PADDING: Pixels = px(84.);

#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_HEIGHT: Pixels = px(14.);

/// The system's own caption button is 46px wide.
const WINDOWS_BUTTON_WIDTH: Pixels = px(46.);

const LINUX_BUTTON_SIZE: Pixels = px(24.);
const LINUX_ICON_SIZE: Pixels = px(14.);

/**
 * Window titlebar options for use with [`TitleBar`]. `title` still names
 * the window in the Dock, taskbar and window menus though it is not drawn.
 */
pub fn title_bar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    title_bar_options_for(title, TITLE_BAR_HEIGHT)
}

/**
 * [`title_bar_options`] for a [`TitleBar`] `height` tall: the traffic
 * lights centered in it.
 */
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn title_bar_options_for(title: impl Into<SharedString>, height: Pixels) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        /*
         * Hides the native caption on Windows too; Linux decides through
         * `WindowOptions::window_decorations` instead.
         */
        appears_transparent: true,
        #[cfg(target_os = "macos")]
        traffic_light_position: Some(gpui::point(
            px(12.),
            ((height - TRAFFIC_LIGHT_HEIGHT) / 2.).floor(),
        )),
        #[cfg(not(target_os = "macos"))]
        traffic_light_position: None,
    }
}

/**
 * Window options for a window whose top row is a [`TitleBar`]; fill in
 * the rest with `..`. The bar owns its drags and double-clicks: otherwise
 * macOS keeps its own invisible bar on top, and a double-click there zooms
 * the window even over the bar's buttons.
 */
pub fn title_bar_window_options(title: impl Into<SharedString>) -> WindowOptions {
    title_bar_window_options_for(title, TITLE_BAR_HEIGHT)
}

/// [`title_bar_window_options`] for a [`TitleBar`] `height` tall.
pub fn title_bar_window_options_for(
    title: impl Into<SharedString>,
    height: Pixels,
) -> WindowOptions {
    WindowOptions {
        titlebar: Some(title_bar_options_for(title, height)),
        window_decorations: Some(WindowDecorations::Client),
        app_owns_titlebar_drag: true,
        ..WindowOptions::default()
    }
}

/// Which window buttons a [`TitleBar`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowControls {
    /**
     * The current platform's; none on macOS (the system draws the traffic
     * lights) or with server-side decorations.
     */
    #[default]
    Auto,
    /// Flat minimize/maximize/close buttons flush with the right edge.
    Windows,
    /// Small GNOME-style buttons in the desktop's button layout.
    Linux,
    /**
     * No buttons, and no space kept for macOS's traffic lights either
     * (for a header row that isn't the window's top edge).
     */
    None,
}

impl WindowControls {
    fn resolve(self, window: &Window) -> Self {
        match self {
            Self::Auto if cfg!(target_os = "windows") => Self::Windows,
            Self::Auto
                if cfg!(any(target_os = "linux", target_os = "freebsd"))
                    && matches!(window.window_decorations(), Decorations::Client { .. }) =>
            {
                Self::Linux
            }
            Self::Auto => Self::None,
            other => other,
        }
    }
}

type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/**
 * The window's header row. Dragging it moves the window; double-clicking
 * it zooms the window.
 *
 * Style methods and children apply to the content row between the window
 * buttons (e.g. `.justify_between()`).
 */
#[derive(IntoElement)]
pub struct TitleBar {
    children: SmallVec<[AnyElement; 2]>,
    style: StyleRefinement,
    controls: WindowControls,
    on_close: Option<CloseHandler>,
    height: Pixels,
    transparent: bool,
}

impl TitleBar {
    /// Creates an empty title bar.
    #[must_use]
    pub fn new() -> Self {
        Self {
            children: SmallVec::new(),
            style: StyleRefinement::default(),
            controls: WindowControls::Auto,
            on_close: None,
            height: TITLE_BAR_HEIGHT,
            transparent: false,
        }
    }

    /**
     * The bar's height, [`TITLE_BAR_HEIGHT`] by default. Open the window
     * with [`title_bar_window_options_for`] at the same height, so the
     * macOS traffic lights sit centered in it.
     */
    #[must_use]
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    /**
     * No fill and no bottom border: the bar shows what is behind it, for a
     * window whose panes run up under it (a sidebar to the top edge).
     */
    #[must_use]
    pub fn transparent(mut self) -> Self {
        self.transparent = true;
        self
    }

    /// Which window buttons to draw. Defaults to [`WindowControls::Auto`].
    #[must_use]
    pub fn controls(mut self, controls: WindowControls) -> Self {
        self.controls = controls;
        self
    }

    /**
     * Runs instead of closing the window when the drawn close button is
     * clicked (e.g. to ask about unsaved changes, then call
     * `window.remove_window()`). Without it the button closes the window.
     */
    #[must_use]
    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl Default for TitleBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for TitleBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for TitleBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        /*
         * The window only starts moving once a press on the bar also moves,
         * so plain clicks stay clicks.
         */
        let pressed = window.use_keyed_state("ui-title-bar-pressed", cx, |_, _| false);
        let c = cx.theme().colors;
        let controls = self.controls.resolve(window);
        let maximized = window.is_maximized();

        let (left, right) = match controls {
            WindowControls::Windows => (
                Vec::new(),
                vec![
                    WindowButton::Minimize,
                    WindowButton::Maximize,
                    WindowButton::Close,
                ],
            ),
            WindowControls::Linux => linux_layout(window, cx),
            WindowControls::Auto | WindowControls::None => (Vec::new(), Vec::new()),
        };
        let row = |side, list: Vec<WindowButton>| {
            (!list.is_empty()).then(|| {
                control_row(
                    controls,
                    side,
                    list,
                    maximized,
                    self.on_close.as_ref(),
                    window,
                    cx,
                )
            })
        };
        let left = row("left", left);
        let right = row("right", right);

        let mut content = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .px_4();
        #[cfg(target_os = "macos")]
        if self.controls == WindowControls::Auto {
            content = content.pl(TRAFFIC_LIGHT_PADDING);
        }
        if left.is_some() {
            content = content.pl_2();
        }
        content.style().refine(&self.style);

        let (down, up, up_out, moved) =
            (pressed.clone(), pressed.clone(), pressed.clone(), pressed);
        div()
            .id("ui-title-bar")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(self.height)
            .when(!self.transparent, |bar| {
                bar.border_b_1().border_color(c.border).bg(c.chrome)
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down.write(cx, true);
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up.write(cx, false);
            })
            .on_mouse_down_out(move |_, _, cx| {
                up_out.write(cx, false);
            })
            .on_mouse_move(move |_, window, cx| {
                if *moved.read(cx) {
                    moved.write(cx, false);
                    window.start_window_move();
                }
            })
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    if cfg!(target_os = "macos") {
                        window.titlebar_double_click();
                    } else if window.is_resizable() {
                        // As the maximize button: a fixed-size window has none.
                        window.zoom_window();
                    }
                }
            })
            .when(controls == WindowControls::Linux, |this| {
                this.on_mouse_down(MouseButton::Right, |event, window, _| {
                    window.show_window_menu(event.position);
                })
            })
            .children(left)
            .child(content.children(self.children))
            .children(right)
    }
}

fn control_row(
    controls: WindowControls,
    side: &str,
    list: Vec<WindowButton>,
    maximized: bool,
    on_close: Option<&CloseHandler>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("ui-window-controls-{side}")))
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .when(controls == WindowControls::Linux, |row| row.gap_3().px_3())
        .children(list.into_iter().filter_map(|button| {
            let enabled = match button {
                WindowButton::Minimize => window.is_minimizable(),
                WindowButton::Maximize => window.is_resizable(),
                WindowButton::Close => true,
            };
            enabled.then(|| control_button(controls, button, maximized, on_close.cloned(), cx))
        }))
}

/// GNOME's `gtk-decoration-layout`, or minimize/maximize/close on the right.
fn linux_layout(window: &Window, cx: &App) -> (Vec<WindowButton>, Vec<WindowButton>) {
    let supported = window.window_controls();
    let keep = |button: &WindowButton| match button {
        WindowButton::Minimize => supported.minimize,
        WindowButton::Maximize => supported.maximize,
        WindowButton::Close => true,
    };
    match cx.button_layout() {
        Some(layout) => (
            layout.left.into_iter().flatten().filter(keep).collect(),
            layout.right.into_iter().flatten().filter(keep).collect(),
        ),
        None => (
            Vec::new(),
            [
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close,
            ]
            .into_iter()
            .filter(keep)
            .collect(),
        ),
    }
}

fn control_button(
    style: WindowControls,
    button: WindowButton,
    maximized: bool,
    on_close: Option<CloseHandler>,
    cx: &App,
) -> AnyElement {
    let c = cx.theme().colors;
    let (id, area) = match button {
        WindowButton::Minimize => ("ui-window-minimize", WindowControlArea::Min),
        WindowButton::Maximize => ("ui-window-maximize", WindowControlArea::Max),
        WindowButton::Close => ("ui-window-close", WindowControlArea::Close),
    };
    let windows = style == WindowControls::Windows;
    let icon = match (windows, button) {
        (true, WindowButton::Minimize) => IconName::WindowMinimize,
        (true, WindowButton::Maximize) if maximized => IconName::WindowRestore,
        (true, WindowButton::Maximize) => IconName::WindowMaximize,
        (true, WindowButton::Close) => IconName::WindowClose,
        (false, WindowButton::Minimize) => IconName::Minus,
        (false, WindowButton::Maximize) if maximized => IconName::Copy,
        (false, WindowButton::Maximize) => IconName::Square,
        (false, WindowButton::Close) => IconName::X,
    };
    let is_close = button == WindowButton::Close;

    /*
     * On Windows the system runs its own caption buttons; everywhere else,
     * and for a close the app wants to intercept, the click is ours.
     */
    let system = cfg!(target_os = "windows") && windows && !(is_close && on_close.is_some());
    let action = move |window: &mut Window, cx: &mut App| match button {
        WindowButton::Minimize => window.minimize_window(),
        WindowButton::Maximize => window.zoom_window(),
        WindowButton::Close => match &on_close {
            Some(handler) => handler(window, cx),
            None => window.remove_window(),
        },
    };

    let base = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .occlude()
        .text_color(c.foreground)
        .when(system, |this| this.window_control_area(area))
        .when(!system, |this| {
            this.on_mouse_down(MouseButton::Left, |_, window, cx| {
                // Keep the bar from starting a window move or taking focus.
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |event, window, cx| {
                if event.standard_click() {
                    action(window, cx);
                }
            })
        });

    if windows {
        let (hover_bg, hover_text): (Hsla, Hsla) = if is_close {
            (c.destructive, c.destructive_foreground)
        } else {
            (c.ghost_hover, c.accent_foreground)
        };
        base.w(WINDOWS_BUTTON_WIDTH)
            .h_full()
            .hover(move |this| this.bg(hover_bg).text_color(hover_text))
            .active(move |this| this.bg(hover_bg.opacity(0.8)).text_color(hover_text))
            .child(Icon::new(icon).size_px(px(12.)))
            .into_any_element()
    } else {
        /*
         * Pills on the radius scale: square at the default radius of 0,
         * round like GNOME's once the app raises it.
         */
        base.size(LINUX_BUTTON_SIZE)
            .rounded(cx.theme().radius(Radius::Full))
            .bg(c.secondary)
            .text_color(c.secondary_foreground)
            .hover(|this| this.bg(c.ghost_hover).text_color(c.accent_foreground))
            .active(|this| this.bg(c.border))
            .child(Icon::new(icon).size_px(LINUX_ICON_SIZE))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{Context, Modifiers, Render, TestAppContext};

    use super::*;

    struct Bar {
        controls: WindowControls,
        closed: Rc<Cell<usize>>,
    }

    impl Render for Bar {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let closed = self.closed.clone();
            div().size_full().child(
                TitleBar::new()
                    .controls(self.controls)
                    .on_close(move |_, _| closed.set(closed.get() + 1))
                    .child("app"),
            )
        }
    }

    #[gpui::test]
    fn linux_close_runs_on_close(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let closed = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view({
            let closed = closed.clone();
            move |_, _| Bar {
                controls: WindowControls::Linux,
                closed,
            }
        });
        cx.run_until_parked();
        for id in ["ui-window-minimize", "ui-window-maximize"] {
            assert!(cx.debug_bounds(id).is_some(), "{id} drawn");
        }
        let close = cx.debug_bounds("ui-window-close").expect("close drawn");
        cx.simulate_click(close.center(), Modifiers::none());
        assert_eq!(closed.get(), 1);
    }

    #[gpui::test]
    fn no_buttons_when_none(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Bar {
            controls: WindowControls::None,
            closed: Rc::default(),
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("ui-window-close").is_none());
    }
}
