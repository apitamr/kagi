/*!
 * The filter tree behind [`FilterBuilder`](super::FilterBuilder): groups of
 * conditions joined by AND or OR. No GPUI; the app turns the finished tree
 * into whatever its backend filters with.
 */

use gpui::SharedString;

/// What a column holds, which decides the operators it offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    /// Text.
    Text,
    /// Numbers.
    Number,
    /// Dates and times, typed as text in the app's format.
    Date,
    /// True or false.
    Boolean,
    /// Shapes (a `PostGIS` column's): matched by their text, or by where they lie.
    Spatial,
}

impl FilterKind {
    /// The operators offered for this kind, the first being the default.
    #[must_use]
    pub fn operators(self) -> &'static [FilterOp] {
        use FilterOp::{
            Between, Contains, EndsWith, Eq, Ge, Gt, InArea, IsFalse, IsNull, IsTrue, Le, Lt,
            NotContains, NotEq, NotNull, StartsWith,
        };
        match self {
            Self::Text => &[
                Contains,
                Eq,
                NotEq,
                NotContains,
                StartsWith,
                EndsWith,
                IsNull,
                NotNull,
            ],
            Self::Number | Self::Date => &[Eq, NotEq, Lt, Le, Gt, Ge, Between, IsNull, NotNull],
            Self::Boolean => &[IsTrue, IsFalse, IsNull, NotNull],
            Self::Spatial => &[Contains, InArea, Eq, NotEq, NotContains, IsNull, NotNull],
        }
    }
}

/// A comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    /// Equal to.
    Eq,
    /// Not equal to.
    NotEq,
    /// Less than.
    Lt,
    /// Less than or equal to.
    Le,
    /// Greater than.
    Gt,
    /// Greater than or equal to.
    Ge,
    /// Text contains.
    Contains,
    /// Text does not contain.
    NotContains,
    /// Text starts with.
    StartsWith,
    /// Text ends with.
    EndsWith,
    /// Between two values, both included.
    Between,
    /// Is NULL.
    IsNull,
    /// Is not NULL.
    NotNull,
    /// Is true.
    IsTrue,
    /// Is false.
    IsFalse,
    /**
     * Lies, at least in part, within a box given as `west south, east
     * north` (a shape's bounding box touches it).
     */
    InArea,
}

impl FilterOp {
    /// How many values the operator compares with (0, 1 or 2).
    #[must_use]
    pub fn operands(self) -> usize {
        match self {
            Self::IsNull | Self::NotNull | Self::IsTrue | Self::IsFalse => 0,
            Self::Between => 2,
            _ => 1,
        }
    }

    /// The text shown for it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Eq => "equals",
            Self::NotEq => "does not equal",
            Self::Lt => "is less than",
            Self::Le => "is at most",
            Self::Gt => "is greater than",
            Self::Ge => "is at least",
            Self::Contains => "contains",
            Self::NotContains => "does not contain",
            Self::StartsWith => "starts with",
            Self::EndsWith => "ends with",
            Self::Between => "is between",
            Self::IsNull => "is NULL",
            Self::NotNull => "is not NULL",
            Self::IsTrue => "is true",
            Self::IsFalse => "is false",
            Self::InArea => "is in area",
        }
    }

    /// A stable name, for select values.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::NotEq => "ne",
            Self::Lt => "lt",
            Self::Le => "le",
            Self::Gt => "gt",
            Self::Ge => "ge",
            Self::Contains => "contains",
            Self::NotContains => "not-contains",
            Self::StartsWith => "starts",
            Self::EndsWith => "ends",
            Self::Between => "between",
            Self::IsNull => "null",
            Self::NotNull => "not-null",
            Self::IsTrue => "true",
            Self::IsFalse => "false",
            Self::InArea => "in-area",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        [
            FilterKind::Text.operators(),
            FilterKind::Number.operators(),
            FilterKind::Boolean.operators(),
            FilterKind::Spatial.operators(),
        ]
        .into_iter()
        .flatten()
        .copied()
        .find(|op| op.key() == key)
    }
}

/// A column that can be filtered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterColumn {
    /// The name the app gets back in conditions.
    pub name: SharedString,
    /// The text shown (defaults to the name).
    pub label: SharedString,
    /// What it holds.
    pub kind: FilterKind,
}

impl FilterColumn {
    /// A column shown under its own name.
    #[must_use]
    pub fn new(name: impl Into<SharedString>, kind: FilterKind) -> Self {
        let name = name.into();
        Self {
            label: name.clone(),
            name,
            kind,
        }
    }

    /// Shows `label` instead of the name.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
}

/// How the children of a group combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    /// Every child must hold.
    And,
    /// Some child must hold.
    Or,
}

/// Identifies a node while the model lives. Ids are never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FilterId(pub(super) u32);

impl FilterId {
    /// The id as a number, e.g. for an element id.
    #[must_use]
    pub fn index(self) -> u32 {
        self.0
    }
}

/// One comparison of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterCondition {
    pub(super) id: FilterId,
    /// The column's name.
    pub column: SharedString,
    /// The comparison.
    pub op: FilterOp,
    /// The value, as typed (the lower bound of `Between`).
    pub value: SharedString,
    /// The upper bound of `Between`.
    pub upper: SharedString,
    /**
     * How it joins the condition before it in a filter bar (see
     * `FilterBuilder::flat`), where AND binds tighter than OR, as in SQL;
     * ignored in a tree, where its group's combinator decides.
     */
    pub join: Combinator,
}

impl FilterCondition {
    /// The condition's id.
    #[must_use]
    pub fn id(&self) -> FilterId {
        self.id
    }

    /// Whether every value the operator needs is filled in.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        match self.op.operands() {
            0 => true,
            1 => !self.value.trim().is_empty(),
            _ => !self.value.trim().is_empty() && !self.upper.trim().is_empty(),
        }
    }
}

/// A group or a condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterNode {
    /// A comparison.
    Condition(FilterCondition),
    /// Nested conditions.
    Group(FilterGroup),
}

/// Conditions and groups joined by one combinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterGroup {
    pub(super) id: FilterId,
    /// How the children combine.
    pub combinator: Combinator,
    /// The children, in order.
    pub children: Vec<FilterNode>,
}

impl FilterGroup {
    /// The group's id.
    #[must_use]
    pub fn id(&self) -> FilterId {
        self.id
    }

    /// The group without incomplete conditions or the groups they leave empty: what to filter with.
    #[must_use]
    pub fn pruned(&self) -> Self {
        let children = self
            .children
            .iter()
            .filter_map(|child| match child {
                FilterNode::Condition(c) => c.is_complete().then(|| child.clone()),
                FilterNode::Group(g) => {
                    let g = g.pruned();
                    (!g.children.is_empty()).then_some(FilterNode::Group(g))
                }
            })
            .collect();
        Self {
            id: self.id,
            combinator: self.combinator,
            children,
        }
    }

    /// The conditions in the group and below, in order.
    #[must_use]
    pub fn conditions(&self) -> Vec<&FilterCondition> {
        let mut out = Vec::new();
        for child in &self.children {
            match child {
                FilterNode::Condition(c) => out.push(c),
                FilterNode::Group(g) => out.extend(g.conditions()),
            }
        }
        out
    }

    /**
     * The group as one line, e.g. `(name contains 'a' AND (age > 3 OR
     * age is NULL))`; an empty group is empty.
     */
    #[must_use]
    pub fn describe(&self) -> String {
        let join = match self.combinator {
            Combinator::And => " AND ",
            Combinator::Or => " OR ",
        };
        let parts: Vec<String> = self
            .children
            .iter()
            .map(|child| match child {
                FilterNode::Condition(c) => match c.op.operands() {
                    0 => format!("{} {}", c.column, c.op.label()),
                    1 => format!("{} {} '{}'", c.column, c.op.label(), c.value),
                    _ => format!(
                        "{} {} '{}' and '{}'",
                        c.column,
                        c.op.label(),
                        c.value,
                        c.upper
                    ),
                },
                FilterNode::Group(g) => g.describe(),
            })
            .filter(|part| !part.is_empty())
            .collect();
        match parts.len() {
            0 => String::new(),
            1 => parts.into_iter().next().unwrap_or_default(),
            _ => format!("({})", parts.join(join)),
        }
    }
}

/// The columns and the tree being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterModel {
    columns: Vec<FilterColumn>,
    root: FilterGroup,
    next_id: u32,
}

impl FilterModel {
    /// An empty AND group over `columns`.
    #[must_use]
    pub fn new(columns: Vec<FilterColumn>) -> Self {
        Self {
            columns,
            root: FilterGroup {
                id: FilterId(0),
                combinator: Combinator::And,
                children: Vec::new(),
            },
            next_id: 1,
        }
    }

    /// The columns.
    #[must_use]
    pub fn columns(&self) -> &[FilterColumn] {
        &self.columns
    }

    /// The column called `name`.
    #[must_use]
    pub fn column(&self, name: &str) -> Option<&FilterColumn> {
        self.columns.iter().find(|c| c.name == name)
    }

    /// The top group.
    #[must_use]
    pub fn root(&self) -> &FilterGroup {
        &self.root
    }

    /// Empties the tree.
    pub fn clear(&mut self) {
        self.root.children.clear();
    }

    fn fresh(&mut self) -> FilterId {
        let id = FilterId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Adds a condition on the first column to a group; `None` without such a group or a column.
    pub fn add_condition(&mut self, group: FilterId) -> Option<FilterId> {
        let first = self.columns.first()?;
        let (column, op) = (first.name.clone(), first.kind.operators().first().copied()?);
        group_mut(&mut self.root, group)?;
        let id = self.fresh();
        group_mut(&mut self.root, group)?
            .children
            .push(FilterNode::Condition(FilterCondition {
                id,
                column,
                op,
                value: SharedString::default(),
                upper: SharedString::default(),
                join: Combinator::And,
            }));
        Some(id)
    }

    /// Adds an empty group (AND) to a group.
    pub fn add_group(&mut self, group: FilterId) -> Option<FilterId> {
        group_mut(&mut self.root, group)?;
        let id = self.fresh();
        group_mut(&mut self.root, group)?
            .children
            .push(FilterNode::Group(FilterGroup {
                id,
                combinator: Combinator::And,
                children: Vec::new(),
            }));
        Some(id)
    }

    /// Removes a condition or a group (not the root). Returns whether something went.
    pub fn remove(&mut self, id: FilterId) -> bool {
        fn walk(group: &mut FilterGroup, id: FilterId) -> bool {
            let before = group.children.len();
            group.children.retain(|child| match child {
                FilterNode::Condition(c) => c.id != id,
                FilterNode::Group(g) => g.id != id,
            });
            if group.children.len() != before {
                return true;
            }
            group.children.iter_mut().any(|child| match child {
                FilterNode::Group(g) => walk(g, id),
                FilterNode::Condition(_) => false,
            })
        }
        walk(&mut self.root, id)
    }

    /// Sets how a group's children combine.
    pub fn set_combinator(&mut self, group: FilterId, combinator: Combinator) -> bool {
        group_mut(&mut self.root, group).is_some_and(|g| {
            let changed = g.combinator != combinator;
            g.combinator = combinator;
            changed
        })
    }

    /**
     * Points a condition at another column. An operator the new column
     * doesn't offer becomes its default.
     */
    pub fn set_column(&mut self, condition: FilterId, name: &str) -> bool {
        let Some(column) = self.column(name).cloned() else {
            return false;
        };
        condition_mut(&mut self.root, condition).is_some_and(|c| {
            if c.column == column.name {
                return false;
            }
            c.column = column.name;
            if !column.kind.operators().contains(&c.op) {
                c.op = column.kind.operators()[0];
            }
            true
        })
    }

    /// Changes a condition's operator, if its column offers it.
    pub fn set_op(&mut self, condition: FilterId, op: FilterOp) -> bool {
        let allowed = condition_ref(&self.root, condition)
            .and_then(|c| self.column(&c.column))
            .is_some_and(|column| column.kind.operators().contains(&op));
        allowed
            && condition_mut(&mut self.root, condition).is_some_and(|c| {
                let changed = c.op != op;
                c.op = op;
                changed
            })
    }

    /// Sets how a condition joins the one before it in a filter bar.
    pub fn set_join(&mut self, condition: FilterId, join: Combinator) -> bool {
        condition_mut(&mut self.root, condition).is_some_and(|c| {
            let changed = c.join != join;
            c.join = join;
            changed
        })
    }

    /// Sets a condition's value (the lower bound of `Between`).
    pub fn set_value(&mut self, condition: FilterId, value: impl Into<SharedString>) -> bool {
        let value = value.into();
        condition_mut(&mut self.root, condition).is_some_and(|c| {
            let changed = c.value != value;
            c.value = value;
            changed
        })
    }

    /// Sets the upper bound of a `Between` condition.
    pub fn set_upper(&mut self, condition: FilterId, value: impl Into<SharedString>) -> bool {
        let value = value.into();
        condition_mut(&mut self.root, condition).is_some_and(|c| {
            let changed = c.upper != value;
            c.upper = value;
            changed
        })
    }

    /// A condition by id.
    #[must_use]
    pub fn condition(&self, id: FilterId) -> Option<&FilterCondition> {
        condition_ref(&self.root, id)
    }

    /// The ids of every node still in the tree, for dropping the state kept for removed ones.
    #[must_use]
    pub fn ids(&self) -> Vec<FilterId> {
        fn walk(group: &FilterGroup, out: &mut Vec<FilterId>) {
            out.push(group.id);
            for child in &group.children {
                match child {
                    FilterNode::Condition(c) => out.push(c.id),
                    FilterNode::Group(g) => walk(g, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }
}

fn group_mut(group: &mut FilterGroup, id: FilterId) -> Option<&mut FilterGroup> {
    if group.id == id {
        return Some(group);
    }
    group.children.iter_mut().find_map(|child| match child {
        FilterNode::Group(g) => group_mut(g, id),
        FilterNode::Condition(_) => None,
    })
}

fn condition_ref(group: &FilterGroup, id: FilterId) -> Option<&FilterCondition> {
    group.children.iter().find_map(|child| match child {
        FilterNode::Condition(c) if c.id == id => Some(c),
        FilterNode::Group(g) => condition_ref(g, id),
        FilterNode::Condition(_) => None,
    })
}

fn condition_mut(group: &mut FilterGroup, id: FilterId) -> Option<&mut FilterCondition> {
    group.children.iter_mut().find_map(|child| match child {
        FilterNode::Condition(c) if c.id == id => Some(c),
        FilterNode::Group(g) => condition_mut(g, id),
        FilterNode::Condition(_) => None,
    })
}

#[cfg(test)]
mod tests;
