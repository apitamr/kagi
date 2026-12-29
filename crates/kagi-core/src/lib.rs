//! GPUI-free domain model for kagi: profiles, the catalog, queries, results and driver traits.

mod app;
mod assistant;
mod catalog;
mod connections;
mod data;
mod driver;
mod dumps;
mod error;
mod geo;
mod sql;

pub use app::changelog::release_notes;
pub use app::history::{
    HISTORY_LIMIT, History, HistoryItem, HistoryStore, MemoryHistory, Run, SaveOutcome,
    TomlHistoryFile,
};
pub use app::keymap;
pub use app::last_session::{LastSession, RecentConnection};
pub use app::omarchy::{OmarchyTheme, ThemeCandidate, current_theme, match_theme, omarchy_dir};
pub use app::recent_work::{RecentQuery, recent_queries};
pub use assistant::answer::{AnswerPart, answer_parts};
pub use assistant::chat::{
    AnswerEnd, AnswerPiece, ChatId, Exchange, TokenCount, answer_pieces, chat_refusal,
    chat_request, context_limit, context_percent, is_too_long, listed_models, recent_chat,
    that_fit, token_count, unstreamed_answer, was_cut,
};
pub use assistant::prompt::{FailedRun, assistant_question, assistant_rules};
pub use assistant::saved::SavedChats;
pub use assistant::settings::{AssistantService, AssistantSettings, key_hint};
pub use catalog::activity::{Activity, Kill, Phase, age_text, busiest_first};
pub use catalog::alter::{
    AlterPlan, AlterRefused, AlterTarget, NewColumn, StructureChange, alter_statements,
    alters_foreign_keys, primary_key_refusal,
};
pub use catalog::ddl::{
    SchemaTarget, TableDraft, create_database_statement, create_namespace_statement,
    default_column_type, drop_statement, mongo_drop_command, mongo_empty_command, namespace_noun,
    truncate_statement,
};
pub use catalog::diagram::{DiagramColumn, DiagramRelation, DiagramTable, diagram};
pub use connections::connection::{
    ConnectionColor, ConnectionId, ConnectionProfile, Engine, SYSTEM_APPROVAL, SafeMode, SecretRef,
    SshTunnel, TlsMode, TlsOptions, UnixSocket,
};
pub use connections::connection_import::{
    ConnectionImport, ImportNote, ImportSource, export_connections, read_connections,
};
pub use connections::connection_picker::{connection_steps, opened_ago};
pub use connections::database_types::{
    COCKROACH, CRATEDB, DATABASE_TYPES, DORIS, DatabaseCategory, DatabaseType, DumpWith,
    GENERIC_LOGO, OPENSEARCH, PRESTO, SINGLESTORE, VITESS, database_type_of, search_database_types,
    service_of, type_label, type_of_scheme,
};
pub use connections::draft::{DraftErrors, ProfileDraft, SshDraft};
pub use connections::engine_form::{Address, DraftField, EngineForm, FormSection};
pub use connections::groups::group_names;
pub use connections::kafka::KafkaOptions;
pub use connections::mqtt::{
    DEFAULT_KEEP_ALIVE, MQTT_FIELD_MAX, MqttAuth, MqttBinary, MqttDraft, MqttErrors, MqttOptions,
    MqttVersion, MqttWill, SESSION_KEPT_FOR,
};
pub use connections::nats::NatsOptions;
pub use connections::object_store::{
    ObjectStore, StoreDefaults, checks_certificate, deleted_folders, deleted_path,
    endpoint_address, endpoint_error, endpoint_host, folder_crumbs, folder_in_view, key_folder,
    key_name, listing_summary, new_folder_key, place_in_view, place_title, store_defaults,
};
pub use connections::one_entry::{ALL_PASSWORDS, OneEntrySecrets};
pub use data::chart::{
    CHART_ROWS, ChartData, ChartKind, ChartPlan, PIE_SLICES, chart_plan, format_chart_number,
};
pub use data::copy_as::{CopyFormat, in_list};
pub use data::documents::{
    DocumentChange, IdInsert, document_edits, documents_after, new_document_ids, with_ids,
};
pub use data::edit::{
    BINARY_NOT_EDITABLE, CellInput, Changeset, ColumnValue, EditTarget, InsertForm, ONLY_DELETED,
    RowChange, RowEdits,
};
pub use data::excel::{Workbook, excel_workbook};
pub use data::export::{ExportKind, column_kinds};
pub use data::files::{
    BIG_DOWNLOAD, Download, FileKind, Files, Limit, PREVIEW_CAP, Transfer, Upload, claim_download,
    download_path, file_kind, size_text, write_new_file,
};
pub use data::import::{MAX_SOURCE_BYTES, Records, insert_changes};
pub use data::json_edits::{JsonEdits, json_edits};
pub use data::object_id::new_object_id;
pub use data::row_json::{json_keys, row_json, rows_json, texts_json};
pub use driver::{Arrivals, Canceller, Driver, Session, row_changed, stale_row};
pub use dumps::backup::{
    BACKUP_RUNS_KEPT, BackupBook, BackupDraft, BackupEvery, BackupKind, BackupRun, BackupSchedule,
    MAX_BACKUPS_KEPT, WEEKDAYS, backup_file_name, backup_refusal, backups_to_remove,
};
pub use dumps::dump::{
    AUTH_FALLBACK, DumpJob, DumpScope, RestoreFormat, ToolRefusal, ToolReport, ToolRun, ToolTask,
    auth_retry, dump_file_name, offers, restore_counts, sqlite as sqlite_dump, task_run, tool_hint,
    tool_run, written,
};
pub use error::{Error, Result};
pub use geo::area::{Area, declared_srid};
pub use geo::geojson::{
    GeoJsonRow, GeoJsonRows, geojson_as_records, geojson_geometry, read_geojson,
};
pub use geo::geometry::{ewkt, first_spatial, is_geography, is_spatial};
pub use geo::geopackage::{GeoPackageLayer, geopackage_records, is_geopackage};
pub use geo::kml::{is_kml, kml_records, read_kml};
pub use geo::map_tiles;
pub use sql::browse::{
    Browse, BrowseRequest, CompareOp, Dialect, Direction, Filter, FilterClass, filter_class,
};
pub use sql::command_line;
pub use sql::command_line::{exchange_publish_command, produce_command, publish_command};
pub use sql::completion::{
    Completion, CompletionKind, Completions, JoinGraph, LineGrammar, QueryGrammar, SchemaKey,
    complete, complete_elastic, complete_line, complete_mongo, complete_with_joins, mentions_join,
    statement_around,
};
pub use sql::destructive::{Destruction, DestructionKind, Wipe, destructive_statements};
pub use sql::elastic::{ElasticRequest, elastic_requests};
pub use sql::format::{format_range, format_sql};
pub use sql::guard::{UnboundedWrite, WriteKind, unbounded_writes};
pub use sql::lint::{Finding, Severity, check_sql};
pub use sql::params::{bind_params, find_params, literal};
/// How Kagi names itself to the servers it talks HTTP to (tile servers' terms ask for it).
pub const USER_AGENT: &str = concat!(
    "Kagi/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/apitamr/kagi)"
);
pub use app::part_file::{Durability, PART_EXTENSION, PartFile, replace_file};
pub use app::preferences::{
    Confirmations, EDITOR_FONT_SIZES, EditorSettings, GridDensity, LINE_SPACINGS, MapSettings,
    QuerySettings, ROW_LIMITS, ScriptErrors, StartupSettings, TAB_SIZES, TABLE_SQL_LINES,
    UI_TEXT_SIZES, UiSize, UpdateSettings, custom_scale,
};
pub use app::settings::{
    Appearance, DesignStyle, DiagramLines, DiagramSettings, NamedThemes, Settings,
};
pub use app::snippets::{SnippetsFile, SqlSnippet, snippets_for, valid_trigger};
pub use app::steps::{STEPS_KEPT, Steps};
pub use app::tab_split::{Pane, TabSplit};
pub use app::tab_trail::TabTrail;
pub use app::tabs::{MemoryTabs, OpenTabs, SavedTab, SavedTabs, TabsStore, TomlTabsFile};
pub use app::update::{Cpu, Offer, Package, Release, ReleaseAsset, Version, offer};
pub use catalog::relations::{RowLink, follow_key, guessed_keys, link_columns};
pub use catalog::roles::{
    Grant, GrantAction, GrantTarget, NewRole, RoleStatement, create_role, drop_role, grant_role,
    mysql_account, role_noun,
};
pub use catalog::schema::{
    AUTO_INCREMENT, BuiltinFunction, Catalog, ColumnDef, Databases, DbObject, ForeignKeyDef,
    IndexDef, Namespace, PublishFrom, Role, Routine, RoutineKind, StructureColumn, TableDef,
    TableKind, TableStructure,
};
pub use catalog::schema_compare::{
    SchemaTables, TableDiff, TableDifference, compare_schemas, schema_text, sync_script,
};
pub use catalog::structure_draft::{
    ColumnField, DraftColumn, KeyText, ReferentialAction, StructureDraft,
};
pub use connections::profiles::{Profiles, password_of, registry_secret_of};
pub use connections::secrets::{MemorySecrets, SecretStore};
pub use connections::store::{MemoryStore, ProfileStore, Saved, TomlFileStore};
pub use connections::url::{UrlDraft, UrlTls};
pub use data::bson_types::{BsonType, FieldAt, field_at_row, retype_field};
pub use data::query::{
    Column, QueryRequest, ResultSet, Value, duration_text, grouped, quote_identifier, select_all,
};
pub use data::selection::SelectionSummary;
pub use dumps::tool_download::{
    MONGO_APPLE_TEAM, MONGO_TOOLS, MONGO_TOOLS_FEED, ToolBuild, ToolSigning, ToolSystem,
    is_downloadable, pick_tool_build, tool_in_archive, verify_tool_signature,
};
pub use geo::reproject::{Keyed, MapSource, shapes_on_map};
pub use geo::shapefile::{ShapefileFiles, is_shapefile, shapefile_records};
pub use geo::shapes::{Shape, ShapePart, parse_shape};
pub use sql::plan::{
    PlanStep, Planner, SHOWPLAN_OFF, SHOWPLAN_ON, explain_sql, read_plan, showplan_statement,
};
pub use sql::query_source::editable_target;
pub use sql::replace::{Replacement, replace_plan, saves_back};
pub use sql::safety::{changes_data, changes_schema_whatever_it_shows};
pub use sql::script::{Script, StepOutcome, StepState};
pub use sql::sql_scan::fill_placeholders;
pub use sql::transaction::{
    CommitMode, IN_TRANSACTION, SavepointSql, Scope, Transaction, TransactionSql, Wrap, run_wrapped,
};
