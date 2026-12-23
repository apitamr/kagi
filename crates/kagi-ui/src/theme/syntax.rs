/*!
 * Syntax highlighting tokens for the code editor.
 *
 * Kept apart from [`super::ThemeColors`], whose slots mirror shadcn/ui.
 * Hues are muted so code sits comfortably next to the neutral palette.
 */

use gpui::Hsla;

use super::color::{gray, oklch};

/// Colors of highlighted code and of the editor's own marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyntaxColors {
    /// Comments (drawn in italic).
    pub comment: Hsla,
    /// Keywords, storage classes, `self`/`this`.
    pub keyword: Hsla,
    /// String and character literals.
    pub string: Hsla,
    /// Escape sequences inside strings.
    pub escape: Hsla,
    /// Numbers.
    pub number: Hsla,
    /// Booleans, `null` and other named constants.
    pub constant: Hsla,
    /// Function and method names, macros, constructors.
    pub function: Hsla,
    /// Type names.
    pub type_name: Hsla,
    /// Fields, properties and object keys.
    pub property: Hsla,
    /// Operators.
    pub operator: Hsla,
    /// Brackets, commas and other punctuation.
    pub punctuation: Hsla,
    /// Attributes, decorators and labels.
    pub attribute: Hsla,
    /// Markup tags.
    pub tag: Hsla,
    /// Background of search matches.
    pub search_match: Hsla,
    /// Brief highlight of yanked (copied) text.
    pub yank: Hsla,
    /// Diagnostics (squiggles and gutter marks), by severity.
    pub error: Hsla,
    /// Warning diagnostics.
    pub warning: Hsla,
    /// Informational diagnostics.
    pub info: Hsla,
    /// Hints.
    pub hint: Hsla,
}

impl SyntaxColors {
    /// Light mode.
    #[must_use]
    pub fn light() -> Self {
        Self {
            comment: gray(0.556),
            keyword: oklch(0.49, 0.17, 300.0, 1.0),
            string: oklch(0.52, 0.12, 150.0, 1.0),
            escape: oklch(0.55, 0.14, 70.0, 1.0),
            number: oklch(0.56, 0.15, 45.0, 1.0),
            constant: oklch(0.56, 0.15, 45.0, 1.0),
            function: oklch(0.50, 0.15, 255.0, 1.0),
            type_name: oklch(0.52, 0.11, 80.0, 1.0),
            property: oklch(0.49, 0.09, 205.0, 1.0),
            operator: gray(0.42),
            punctuation: gray(0.50),
            attribute: oklch(0.53, 0.13, 350.0, 1.0),
            tag: oklch(0.52, 0.16, 25.0, 1.0),
            search_match: oklch(0.85, 0.15, 90.0, 0.55),
            yank: oklch(0.82, 0.10, 250.0, 0.55),
            error: oklch(0.577, 0.245, 27.325, 1.0),
            warning: oklch(0.70, 0.16, 70.0, 1.0),
            info: oklch(0.55, 0.15, 250.0, 1.0),
            hint: gray(0.556),
        }
    }

    /// Dark mode.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            comment: gray(0.60),
            keyword: oklch(0.76, 0.12, 300.0, 1.0),
            string: oklch(0.78, 0.11, 150.0, 1.0),
            escape: oklch(0.80, 0.11, 70.0, 1.0),
            number: oklch(0.78, 0.11, 50.0, 1.0),
            constant: oklch(0.78, 0.11, 50.0, 1.0),
            function: oklch(0.77, 0.10, 250.0, 1.0),
            type_name: oklch(0.82, 0.09, 85.0, 1.0),
            property: oklch(0.78, 0.07, 205.0, 1.0),
            operator: gray(0.80),
            punctuation: gray(0.68),
            attribute: oklch(0.77, 0.10, 350.0, 1.0),
            tag: oklch(0.74, 0.13, 25.0, 1.0),
            search_match: oklch(0.70, 0.13, 90.0, 0.40),
            yank: oklch(0.55, 0.12, 250.0, 0.55),
            error: oklch(0.704, 0.191, 22.216, 1.0),
            warning: oklch(0.80, 0.14, 80.0, 1.0),
            info: oklch(0.72, 0.12, 250.0, 1.0),
            hint: gray(0.60),
        }
    }
}
