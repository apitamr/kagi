/*!
 * Languages the editor can highlight, and their tree-sitter grammars.
 *
 * Each grammar is compiled in only with its Cargo feature (`lang-rust`, ...; `lang-all` for every one);
 * without it a language edits as plain text. Redis needs no grammar: it has a small tokenizer of its own.
 */

use tree_sitter::Query;

/// A language the [`super::Editor`] knows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Language {
    /// No highlighting.
    #[default]
    PlainText,
    /// Rust (`lang-rust`).
    Rust,
    /// Go (`lang-go`).
    Go,
    /// JavaScript and JSX (`lang-javascript`).
    JavaScript,
    /// TypeScript (`lang-typescript`).
    TypeScript,
    /// TypeScript with JSX (`lang-typescript`).
    Tsx,
    /// SQL, PostgreSQL flavored (`lang-sql`).
    Sql,
    /// MongoDB shell scripts (`lang-mongo`): JavaScript with `db` and `$operators` picked out.
    Mongo,
    /// Redis commands (built in, no feature needed).
    Redis,
    /// JSON (`lang-json`).
    Json,
    /// Python (`lang-python`).
    Python,
    /// Bash and other POSIX shells (`lang-bash`).
    Bash,
    /// CSS (`lang-css`).
    Css,
    /// HTML (`lang-html`).
    Html,
    /// YAML (`lang-yaml`).
    Yaml,
    /// TOML (`lang-toml`).
    Toml,
    /// C (`lang-c`).
    C,
}

impl Language {
    /// Every language, in display order.
    pub const ALL: [Self; 17] = [
        Self::PlainText,
        Self::Rust,
        Self::Go,
        Self::JavaScript,
        Self::TypeScript,
        Self::Tsx,
        Self::Sql,
        Self::Mongo,
        Self::Redis,
        Self::Json,
        Self::Python,
        Self::Bash,
        Self::Css,
        Self::Html,
        Self::Yaml,
        Self::Toml,
        Self::C,
    ];

    /// Human-readable name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::PlainText => "Plain Text",
            Self::Rust => "Rust",
            Self::Go => "Go",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TSX",
            Self::Sql => "PostgreSQL",
            Self::Mongo => "MongoDB",
            Self::Redis => "Redis",
            Self::Json => "JSON",
            Self::Python => "Python",
            Self::Bash => "Bash",
            Self::Css => "CSS",
            Self::Html => "HTML",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::C => "C",
        }
    }

    /// Looks a language up by file extension (without the dot), ignoring case.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        Some(match extension.to_ascii_lowercase().as_str() {
            "txt" | "text" => Self::PlainText,
            "rs" => Self::Rust,
            "go" => Self::Go,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "sql" | "psql" | "pgsql" => Self::Sql,
            "mongo" | "mongodb" => Self::Mongo,
            "redis" => Self::Redis,
            "json" | "jsonc" => Self::Json,
            "py" | "pyi" => Self::Python,
            "sh" | "bash" | "zsh" => Self::Bash,
            "css" => Self::Css,
            "html" | "htm" => Self::Html,
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            "c" | "h" => Self::C,
            _ => return None,
        })
    }

    /// Looks a language up by name or common alias ("postgres", "ts", "golang", ...), ignoring case.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|lang| lang.name().to_ascii_lowercase() == name)
            .or_else(|| {
                Some(match name.as_str() {
                    "plain" | "plaintext" | "text" => Self::PlainText,
                    "golang" => Self::Go,
                    "postgres" | "postgresql" | "psql" | "pgsql" | "sql" => Self::Sql,
                    "mongodb" | "mongosh" | "mongo" => Self::Mongo,
                    "shell" | "sh" | "zsh" => Self::Bash,
                    _ => Self::from_extension(&name)?,
                })
            })
    }

    /// Whether this build highlights the language (its feature is on).
    #[must_use]
    pub fn is_available(self) -> bool {
        self == Self::Redis || self.grammar().is_some()
    }

    /// Token that starts a line comment, if the language has one.
    #[must_use]
    pub fn line_comment(self) -> Option<&'static str> {
        match self {
            Self::Rust
            | Self::Go
            | Self::JavaScript
            | Self::TypeScript
            | Self::Tsx
            | Self::Mongo
            | Self::C => Some("//"),
            Self::Sql => Some("--"),
            Self::Python | Self::Bash | Self::Yaml | Self::Toml | Self::Redis => Some("#"),
            Self::PlainText | Self::Json | Self::Css | Self::Html => None,
        }
    }

    /// Whether indentation is conventionally done with tabs (gofmt).
    #[must_use]
    pub fn uses_tabs(self) -> bool {
        self == Self::Go
    }

    /// Quote characters that auto-pair while typing. Rust leaves `'` alone because of lifetimes.
    pub(crate) fn pair_quotes(self) -> &'static [char] {
        match self {
            Self::Rust => &['"'],
            Self::Html | Self::Python | Self::Bash | Self::Yaml | Self::Toml | Self::Sql => {
                &['"', '\'']
            }
            _ => &['"', '\'', '`'],
        }
    }

    /// Whether a trailing `:` opens an indented block.
    pub(crate) fn colon_indents(self) -> bool {
        matches!(self, Self::Python | Self::Yaml)
    }

    #[allow(clippy::too_many_lines)] // One arm per language.
    pub(crate) fn grammar(self) -> Option<&'static Grammar> {
        macro_rules! grammar {
            ($feature:literal, $language:expr, $query:expr) => {{
                #[cfg(feature = $feature)]
                {
                    static CELL: std::sync::OnceLock<Grammar> = std::sync::OnceLock::new();
                    Some(CELL.get_or_init(|| Grammar::new($language.into(), &$query)))
                }
                #[cfg(not(feature = $feature))]
                {
                    None
                }
            }};
        }
        match self {
            Self::PlainText | Self::Redis => None,
            Self::Rust => grammar!(
                "lang-rust",
                tree_sitter_rust::LANGUAGE,
                tree_sitter_rust::HIGHLIGHTS_QUERY
            ),
            Self::Go => grammar!(
                "lang-go",
                tree_sitter_go::LANGUAGE,
                tree_sitter_go::HIGHLIGHTS_QUERY
            ),
            Self::JavaScript => grammar!(
                "lang-javascript",
                tree_sitter_javascript::LANGUAGE,
                [
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY
                ]
                .join("\n")
            ),
            Self::TypeScript => grammar!(
                "lang-typescript",
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
                [
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY
                ]
                .join("\n")
            ),
            Self::Tsx => grammar!(
                "lang-typescript",
                tree_sitter_typescript::LANGUAGE_TSX,
                [
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY
                ]
                .join("\n")
            ),
            Self::Sql => grammar!(
                "lang-sql",
                tree_sitter_sequel::LANGUAGE,
                [SQL_QUERY, tree_sitter_sequel::HIGHLIGHTS_QUERY].join("\n")
            ),
            Self::Mongo => grammar!(
                "lang-mongo",
                tree_sitter_javascript::LANGUAGE,
                // Earlier patterns win, so the Mongo ones go first.
                [MONGO_QUERY, tree_sitter_javascript::HIGHLIGHT_QUERY].join("\n")
            ),
            Self::Json => grammar!(
                "lang-json",
                tree_sitter_json::LANGUAGE,
                tree_sitter_json::HIGHLIGHTS_QUERY
            ),
            Self::Python => grammar!(
                "lang-python",
                tree_sitter_python::LANGUAGE,
                tree_sitter_python::HIGHLIGHTS_QUERY
            ),
            Self::Bash => grammar!(
                "lang-bash",
                tree_sitter_bash::LANGUAGE,
                tree_sitter_bash::HIGHLIGHT_QUERY
            ),
            Self::Css => grammar!(
                "lang-css",
                tree_sitter_css::LANGUAGE,
                tree_sitter_css::HIGHLIGHTS_QUERY
            ),
            Self::Html => grammar!(
                "lang-html",
                tree_sitter_html::LANGUAGE,
                tree_sitter_html::HIGHLIGHTS_QUERY
            ),
            Self::Yaml => grammar!(
                "lang-yaml",
                tree_sitter_yaml::LANGUAGE,
                tree_sitter_yaml::HIGHLIGHTS_QUERY
            ),
            Self::Toml => grammar!(
                "lang-toml",
                tree_sitter_toml_ng::LANGUAGE,
                tree_sitter_toml_ng::HIGHLIGHTS_QUERY
            ),
            Self::C => grammar!(
                "lang-c",
                tree_sitter_c::LANGUAGE,
                tree_sitter_c::HIGHLIGHT_QUERY
            ),
        }
    }
}

/**
 * Numbers for SQL: the stock query's patterns are Lua patterns (`%d`,
 * written for Neovim) that never match here, and come after a generic
 * `@string` capture that would win anyway.
 */
#[cfg(feature = "lang-sql")]
const SQL_QUERY: &str = r#"
((literal) @number (#match? @number "^[-+]?([0-9]+[.]?[0-9]*|[.][0-9]+)$"))
"#;

#[cfg(feature = "lang-mongo")]
const MONGO_QUERY: &str = r#"
((identifier) @variable.builtin (#any-of? @variable.builtin "db" "rs" "sh"))
((property_identifier) @keyword (#match? @keyword "^\\$"))
(pair key: (string) @keyword (#match? @keyword "^.\\$"))
((string) @keyword (#match? @keyword "^.\\$[a-zA-Z]"))
((identifier) @function.builtin
  (#any-of? @function.builtin "ObjectId" "ISODate" "NumberLong" "NumberInt" "NumberDecimal" "UUID" "Timestamp"))
"#;

/// A compiled grammar and its highlight query.
pub(crate) struct Grammar {
    pub language: tree_sitter::Language,
    pub query: Query,
    /// Highlight for each capture index of `query`.
    pub highlights: Vec<Option<Highlight>>,
}

impl Grammar {
    #[allow(dead_code)] // Unused when every language feature is off.
    fn new(language: tree_sitter::Language, query: &str) -> Self {
        /*
         * The queries ship with the grammar crates and are checked by the
         * tests, so a failure here is a build problem, not user input.
         */
        let query = Query::new(&language, query).expect("grammar's highlight query compiles");
        let highlights = query
            .capture_names()
            .iter()
            .map(|name| Highlight::from_capture(name))
            .collect();
        Self {
            language,
            query,
            highlights,
        }
    }
}

/// What a highlighted span of code is; each maps to a [`crate::theme::SyntaxColors`] slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Highlight {
    Comment,
    Keyword,
    String,
    Escape,
    Number,
    Constant,
    Function,
    Type,
    Property,
    Operator,
    Punctuation,
    Attribute,
    Tag,
    /// Text the app marks as less relevant (e.g. an unknown table); only app highlights use it.
    Dimmed,
}

impl Highlight {
    /// Maps a tree-sitter capture name (`function.method`, ...); `None` for captures that keep the plain text color.
    pub fn from_capture(name: &str) -> Option<Self> {
        let first = name.split('.').next().unwrap_or(name);
        Some(match name {
            "string.special.key" | "property" | "field" => Self::Property,
            "variable.builtin" | "keyword.operator" | "type.qualifier" => Self::Keyword,
            "constant.builtin" | "boolean" => Self::Constant,
            "punctuation.special" => Self::Operator,
            _ => match first {
                "comment" => Self::Comment,
                "keyword" | "conditional" | "repeat" | "include" | "storageclass" | "exception" => {
                    Self::Keyword
                }
                "string" | "character" => Self::String,
                "escape" => Self::Escape,
                "number" | "float" => Self::Number,
                "constant" => Self::Constant,
                "function" | "method" | "constructor" => Self::Function,
                "type" => Self::Type,
                "operator" => Self::Operator,
                "punctuation" | "delimiter" => Self::Punctuation,
                "attribute" | "label" | "annotation" | "decorator" => Self::Attribute,
                "tag" => Self::Tag,
                _ => return None,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_extensions() {
        assert_eq!(Language::from_name("postgres"), Some(Language::Sql));
        assert_eq!(
            Language::from_name("TypeScript"),
            Some(Language::TypeScript)
        );
        assert_eq!(Language::from_name("rs"), Some(Language::Rust));
        assert_eq!(Language::from_extension("YML"), Some(Language::Yaml));
        assert_eq!(Language::from_name("cobol"), None);
    }

    #[test]
    fn capture_names_map_to_slots() {
        assert_eq!(
            Highlight::from_capture("function.method"),
            Some(Highlight::Function)
        );
        assert_eq!(
            Highlight::from_capture("string.special.key"),
            Some(Highlight::Property)
        );
        assert_eq!(Highlight::from_capture("variable"), None);
        assert_eq!(
            Highlight::from_capture("variable.builtin"),
            Some(Highlight::Keyword)
        );
    }

    #[test]
    fn enabled_grammars_compile() {
        for lang in Language::ALL {
            if let Some(grammar) = lang.grammar() {
                assert!(!grammar.highlights.is_empty(), "{}", lang.name());
            }
        }
    }
}
