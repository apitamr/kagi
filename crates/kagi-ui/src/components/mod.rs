//! All components.

mod alert;
mod badge;
mod button;
mod chart;
mod checkbox;
mod color_swatches;
mod command_palette;
mod console;
mod context_menu;
mod dialog;
mod diff_view;
mod dnd;
mod drawing;
mod dropdown_menu;
mod editor;
mod empty_state;
mod erd;
mod export;
mod quoting;
mod svg;
mod svg_image;
pub use quoting::Quoting;
pub(crate) use quoting::json_string;
pub use svg::svg_to_png;
mod filter_builder;
mod form;
mod import;
mod input;
mod input_group;
mod kbd;
mod label_swatches;
mod look_picker;
mod menu;
mod number_input;
mod pagination;
mod pending_changes;
mod progress;
mod query_history;
mod query_plan;
mod resizable;
mod rich_text;
mod row_diff;
mod scroll_area;
mod segmented;
mod select;
mod separator;
mod shape_map;
mod shape_view;
mod sheet;
mod sidebar;
mod skeleton;
mod spinner;
mod switch;
mod tab_bar;
mod table;
mod table_skeleton;
mod tabs;
mod theme_picker;
mod title_bar;
mod toast;
mod toggle;
mod tooltip;
mod tree;
mod value_view;
mod virtual_list;

pub use alert::{Alert, AlertVariant};
pub use badge::{Badge, BadgeVariant};
pub use button::{Button, ButtonVariant};
pub use chart::{
    AreaChart, AreaFill, BarChart, BarVariant, ChartPicture, ComposedChart, Curve, LegendMarker,
    LineChart, PictureKind, PieChart, PieSlice, RadialBar, RadialChart, RadialShape, Series,
    Stacking, StrokeStyle,
};
pub use checkbox::Checkbox;
pub use color_swatches::{ColorSwatches, Swatch};
pub use command_palette::{Command, CommandPalette, CommandPaletteEvent};
pub use console::{Console, ConsoleEvent, Levels, LogLevel, LogLine, LogLink};
pub use context_menu::ContextMenu;
pub use dialog::Dialog;
pub(crate) use dialog::OnClose;
pub use diff_view::{DiffLayout, DiffView};
pub use dnd::DropPlace;
pub use dropdown_menu::DropdownMenu;
pub use editor::{
    CodeAction, CompletionItem, CompletionKind, Diagnostic, DiagnosticSeverity, Editor,
    EditorEvent, FormatDocument, HighlightStyle, Language, Position, RunStatement, SignatureHelp,
    Snippet, SyntaxContext, SyntaxNode, TextEdit, TextHighlight, VimMapMode, VimMode,
    sql_statement_at, sql_statements,
};
pub use empty_state::EmptyState;
pub use erd::{
    Cardinality, ColumnKey, Erd, ErdColumn, ErdEvent, ErdLineStyle, ErdRelation, ErdTable,
};
pub use export::{
    CellKind, ExportEvent, ExportFormat, ExportOptions, ExportPanel, ExportRequest, ExportScope,
    ExportState, ExportStatus, IdentQuote, JsonLayout, RowEncoder, SVG_MAX_ROWS, SvgLook,
    XLSX_MAX_COLUMNS, XLSX_MAX_ROWS, export_rows, parse_delimiter, svg_look,
};
pub use filter_builder::{
    Combinator, FilterBuilder, FilterColumn, FilterCondition, FilterEvent, FilterGroup, FilterId,
    FilterKind, FilterModel, FilterNode, FilterOp,
};
pub use form::{Field, Form, FormGroup, Rule};
pub use import::{
    ImportData, ImportError, ImportEvent, ImportFormat, ImportOptions, ImportPanel, ImportRequest,
    Json, JsonError, apply as import_apply, assign as import_assign, auto_map as import_auto_map,
    detect_delimiter, detect_format, read as import_read,
};
pub use input::{Enter as InputNewLine, InputEvent, Submit as InputSubmit, TextInput};
pub use input_group::InputGroup;
pub use kbd::{Kbd, keys_label};
pub use label_swatches::LabelSwatches;
pub use look_picker::{LookItem, LookPicker};
pub use menu::MenuItem;
pub use number_input::{NumberButtons, NumberInput, NumberInputEvent};
pub use pagination::{PageItem, Pagination, page_items};
pub use pending_changes::{PendingBar, PendingEdit, PendingList};
pub use progress::Progress;
pub use query_history::{
    HistoryEntry, HistoryFilter, QueryHistory, QueryHistoryEvent, bucket as history_bucket,
};
pub use query_plan::{PlanNode, QueryPlan, QueryPlanEvent};
pub use resizable::{ResizablePanel, ResizablePanelGroup};
pub use rich_text::{
    Block, BlockKind, InlineStyle, Mark, Pos, RichDocument, RichTextEditor, RichTextEvent,
    Selection, Span,
};
pub use row_diff::{
    ColumnInfo, Comparison, ResultSet, RowChange, RowDiffView, RowStats, Script, ScriptError,
    ScriptOptions,
};
pub use scroll_area::{ScrollArea, ScrollbarVisibility};
pub use segmented::SegmentedControl;
pub use select::{Select, SelectItem};
pub use separator::Separator;
pub use shape_map::{
    MapLayout, MapOutlines, MapPage, MapPicture, MapTiles, PageOrientation, Paper, ShapeFeature,
    ShapeMap, ShapeMapEvent, Tile,
};
pub use shape_view::{ShapeView, ShapeViewPart};
pub use sheet::{Sheet, SheetSide};
pub use sidebar::{SIDEBAR_WIDTH, Sidebar, SidebarGroup, SidebarItem, SidebarSide};
pub use skeleton::Skeleton;
pub use spinner::Spinner;
pub use svg_image::SvgImage;
pub use switch::Switch;
pub use tab_bar::{
    ActivateNextTab, ActivatePrevTab, CloseActiveTab, TabBar, TabBarEvent, TabBarItem, TabList,
    TabSide,
};
pub use table::{
    CellContext, CellEdit, CellEditor, Column, ColumnAlign, NullsOrder, SortDirection, Table,
    TableEvent, TableMenuTarget, TableRange,
};
pub use table_skeleton::TableSkeleton;
pub use tabs::{Tabs, TabsVariant};
pub use theme_picker::ThemePicker;
pub use title_bar::{
    TITLE_BAR_HEIGHT, TRAFFIC_LIGHT_PADDING, TitleBar, WindowControls, title_bar_options,
    title_bar_options_for, title_bar_window_options, title_bar_window_options_for,
};
pub use toast::{DEFAULT_TOAST_DURATION, Toast, ToastId, ToastVariant};
pub use toggle::{Toggle, ToggleGroup, ToggleItem, ToggleVariant};
pub use tooltip::Tooltip;
pub use tree::{CheckState, Tree, TreeColumn, TreeEvent, TreeItem};
pub use value_view::{
    DEFAULT_CELL, JsonText, NULL_CELL, TextSelection, ValueKind, ValueView, detect, pretty_json,
};
pub use virtual_list::{VariableList, VariableListState, VirtualList, VirtualListScrollHandle};

pub(crate) fn init(cx: &mut gpui::App) {
    editor::init(cx);
    input::init(cx);
    number_input::init(cx);
    // After `input::init`: its bindings must win inside a select's search.
    select::init(cx);
    command_palette::init(cx);
    chart::init(cx);
    resizable::init(cx);
    color_swatches::init(cx);
    table::init(cx);
    tabs::init(cx);
    tab_bar::init(cx);
    toggle::init(cx);
    sidebar::init(cx);
    tree::init(cx);
    erd::init(cx);
    console::init(cx);
    value_view::init(cx);
    query_history::init(cx);
    diff_view::init(cx);
    row_diff::init(cx);
    rich_text::init(cx);
}

/**
 * The widest, in characters, a column sized to its content gets (a
 * table's Fit all columns, a row diff's columns), so one long text can't
 * push the others out of view.
 */
pub(crate) const FIT_CHARS: usize = 40;
