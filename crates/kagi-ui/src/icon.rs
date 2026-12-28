//! Icons: a Lucide subset bundled in [`crate::Assets`], plus any SVG your
//! app ships itself.
//!
//! To use your own icons, serve them from your app's [`gpui::AssetSource`],
//! chain it onto the library's with [`crate::Assets::chain`], and render them
//! with [`Icon::custom`]:
//!
//! ```ignore
//! gpui_platform::application().with_assets(ui::Assets::chain(MyAssets)).run(|cx| { /* ... */ });
//! Icon::custom("icons/brand-logo.svg")
//! ```
//!
//! Icons are drawn as a mask, so the SVG's own colors are ignored: shapes
//! take the icon color, like the bundled 24x24 stroke icons.

use gpui::{
    App, Hsla, IntoElement, Pixels, RenderOnce, SharedString, Styled, Transformation, Window, svg,
};

use crate::{styled::Sizable, theme::Size};

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        /// Name of a bundled icon.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[allow(missing_docs)]
        pub enum IconName { $($variant),* }

        impl IconName {
            /// Every bundled icon, for galleries and tests.
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            /// Asset path of the SVG.
            #[must_use]
            pub fn path(self) -> &'static str {
                match self { $(Self::$variant => concat!("icons/", $file, ".svg")),* }
            }
        }
    };
}

icons! {
    AlignLeft => "align-left",
    ArrowDown => "arrow-down",
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    ArrowUp => "arrow-up",
    ArrowUpDown => "arrow-up-down",
    ArrowUpRight => "arrow-up-right",
    Bell => "bell",
    Binary => "binary",
    Bold => "bold",
    Box => "box",
    Braces => "braces",
    Brackets => "brackets",
    Calendar => "calendar",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    ChevronsLeft => "chevrons-left",
    ChevronsRight => "chevrons-right",
    ChevronsUpDown => "chevrons-up-down",
    CircleAlert => "circle-alert",
    CircleCheck => "circle-check",
    CircleHelp => "circle-question-mark",
    CircleStop => "circle-stop",
    CircleX => "circle-x",
    Clock => "clock",
    Cloud => "cloud",
    Code => "code",
    Command => "command",
    Component => "component",
    Columns => "columns-3",
    Columns2 => "columns-2",
    Copy => "copy",
    Database => "database",
    Download => "download",
    Ellipsis => "ellipsis",
    EllipsisVertical => "ellipsis-vertical",
    ExternalLink => "external-link",
    Eye => "eye",
    EyeOff => "eye-off",
    File => "file",
    FileArchive => "file-archive",
    FileMusic => "file-music",
    FilePlay => "file-play",
    FileText => "file-text",
    Filter => "funnel",
    FitColumns => "fit-columns",
    Folder => "folder",
    FolderOpen => "folder-open",
    GitBranch => "git-branch",
    GitCommit => "git-commit-horizontal",
    GitMerge => "git-merge",
    GripHorizontal => "grip-horizontal",
    GripVertical => "grip-vertical",
    Hammer => "hammer",
    Heading1 => "heading-1",
    Heading2 => "heading-2",
    Heading3 => "heading-3",
    Heart => "heart",
    House => "house",
    Image => "image",
    ImageOff => "image-off",
    Info => "info",
    Italic => "italic",
    Key => "key",
    LayoutGrid => "layout-grid",
    Link => "link",
    List => "list",
    ListChecks => "list-checks",
    ListOrdered => "list-ordered",
    Loader => "loader-circle",
    LocateFixed => "locate-fixed",
    Lock => "lock",
    LockOpen => "lock-open",
    LogOut => "log-out",
    Mail => "mail",
    Maximize => "maximize",
    Menu => "menu",
    Minus => "minus",
    Moon => "moon",
    Network => "network",
    Package => "package",
    Palette => "palette",
    PanelLeft => "panel-left",
    Pencil => "pencil",
    Percent => "percent",
    Pi => "pi",
    Pilcrow => "pilcrow",
    Pin => "pin",
    PinOff => "pin-off",
    Play => "play",
    Plus => "plus",
    Printer => "printer",
    Quote => "text-quote",
    Redo => "redo-2",
    RefreshCw => "refresh-cw",
    Ruler => "ruler",
    Save => "save",
    Scissors => "scissors",
    Search => "search",
    Send => "send",
    Settings => "settings",
    Share => "share",
    SlidersHorizontal => "sliders-horizontal",
    Sparkles => "sparkles",
    Square => "square",
    SquareCode => "square-code",
    SquareFunction => "square-function",
    Star => "star",
    Strikethrough => "strikethrough",
    Sun => "sun",
    Table => "table",
    Tag => "tag",
    Trash => "trash",
    TriangleAlert => "triangle-alert",
    Type => "type",
    Underline => "underline",
    Undo => "undo-2",
    Upload => "upload",
    User => "user",
    Variable => "variable",
    WindowClose => "window-close",
    WindowMaximize => "window-maximize",
    WindowMinimize => "window-minimize",
    WindowRestore => "window-restore",
    Wrench => "wrench",
    X => "x",
    Zap => "zap",
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
}

/// An icon. Inherits the surrounding text color unless [`Icon::color`] is set.
#[derive(IntoElement)]
pub struct Icon {
    path: SharedString,
    size: Pixels,
    color: Option<Hsla>,
    transformation: Transformation,
}

impl Icon {
    /// Creates an icon of the default size.
    #[must_use]
    pub fn new(name: IconName) -> Self {
        Self::custom(name.path())
    }

    /**
     * An icon from any SVG the app's asset source can load (see the
     * module docs). The path is the asset path, e.g. `"icons/logo.svg"`.
     */
    #[must_use]
    pub fn custom(path: impl Into<SharedString>) -> Self {
        Self {
            path: path.into(),
            size: Size::default().icon_size(),
            color: None,
            transformation: Transformation::default(),
        }
    }

    /// Overrides the color.
    #[must_use]
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Sets an explicit edge length.
    #[must_use]
    pub fn size_px(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// Applies a transformation (e.g. rotation for spinners).
    #[must_use]
    pub fn transform(mut self, transformation: Transformation) -> Self {
        self.transformation = transformation;
        self
    }
}

impl From<IconName> for Icon {
    fn from(name: IconName) -> Self {
        Self::new(name)
    }
}

impl Sizable for Icon {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size.icon_size();
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or_else(|| window.text_style().color);
        svg()
            .flex_none()
            .path(self.path)
            .size(self.size)
            .text_color(color)
            .with_transformation(self.transformation)
    }
}

#[cfg(test)]
mod tests {
    use super::IconName;
    use crate::Assets;

    #[test]
    fn every_icon_is_bundled() {
        for icon in IconName::ALL {
            assert!(
                Assets::get(icon.path()).is_some(),
                "missing {}",
                icon.path()
            );
        }
    }
}
