//! Back and Forward within a table tab: the filters, sort and page shown before.

use gpui::{App, Context, Window};
use kagi_core::{Browse, Filter};

use super::TableTab;

/// Filters in groups joined by OR, as `Browse::filters` holds them.
type Filters = Vec<Vec<(String, Filter)>>;

/// A place Back or Forward returns to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Place {
    browse: Browse,
    /// What the filter bar held unapplied when Back or Forward stepped away.
    draft: Option<Filters>,
}

impl TableTab {
    /// A new filter, sort or page is about to show: Back returns here.
    pub(super) fn leave_place(&mut self) {
        self.steps.left(Place {
            browse: self.browse.clone(),
            draft: None,
        });
    }

    /// The table's columns changed: steps naming the old ones go.
    pub(super) fn forget_places(&mut self) {
        self.steps = kagi_core::Steps::default();
    }

    /// Whether Back (`back`) or Forward has a step in this tab.
    pub fn can_step_place(&self, back: bool) -> bool {
        if self.mode != super::Mode::Data {
            return false;
        }
        if back {
            self.steps.can_go_back()
        } else {
            self.steps.can_go_forward()
        }
    }

    /// Steps to the place before (`back`) or after; `false` when there is none, so the workspace changes tab.
    pub fn step_place(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_step_place(back) {
            return false;
        }
        if self.refuse_while_pending(cx) {
            return true;
        }
        let here = Place {
            browse: self.browse.clone(),
            draft: self.bar_draft(cx),
        };
        let drafted = here.draft.is_some();
        let to = if back {
            self.steps.back(here)
        } else {
            self.steps.forward(here)
        };
        let Some(to) = to else {
            return false;
        };
        if to.browse.filters != self.browse.filters {
            self.forget_total();
        }
        let bar = to.draft.as_ref().unwrap_or(&to.browse.filters);
        if drafted || *bar != self.browse.filters {
            self.show_filters_in_bar(bar, window, cx);
        }
        self.browse = to.browse;
        self.show_browse_in_grid(cx);
        self.load(window, cx);
        true
    }

    /// The bar's finished conditions where they differ from the filters applied.
    fn bar_draft(&self, cx: &App) -> Option<Filters> {
        if !self.filter_open {
            return None;
        }
        let typed = self.bar_groups(cx)?;
        (typed != self.browse.filters).then_some(typed)
    }
}
