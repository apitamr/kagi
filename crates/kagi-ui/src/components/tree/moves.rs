//! Moving items by drag and drop. Pure, no GPUI.

use gpui::SharedString;

use super::TreeItem;
use crate::components::dnd::DropPlace;

fn find<'a>(items: &'a [TreeItem], id: &str) -> Option<&'a TreeItem> {
    items.iter().find_map(|item| {
        if item.id == id {
            Some(item)
        } else {
            find(&item.children, id)
        }
    })
}

fn contains(item: &TreeItem, id: &str) -> bool {
    item.id == id || item.children.iter().any(|c| contains(c, id))
}

fn take(items: &mut Vec<TreeItem>, id: &str) -> Option<TreeItem> {
    if let Some(at) = items.iter().position(|i| i.id == id) {
        return Some(items.remove(at));
    }
    items
        .iter_mut()
        .find_map(|item| take(&mut item.children, id))
}

/// Leaves the item in `slot` when `target` isn't found.
fn insert(items: &mut Vec<TreeItem>, target: &str, place: DropPlace, slot: &mut Option<TreeItem>) {
    if let Some(at) = items.iter().position(|i| i.id == target) {
        let Some(item) = slot.take() else {
            return;
        };
        match place {
            DropPlace::Before => items.insert(at, item),
            DropPlace::After => items.insert(at + 1, item),
            DropPlace::Into => items[at].children.push(item),
        }
        return;
    }
    for parent in items.iter_mut() {
        if slot.is_none() {
            return;
        }
        insert(&mut parent.children, target, place, slot);
    }
}

/// Every id with its parent, depth-first: the tree's shape.
fn shape(
    items: &[TreeItem],
    parent: Option<&SharedString>,
    out: &mut Vec<(SharedString, Option<SharedString>)>,
) {
    for item in items {
        out.push((item.id.clone(), parent.cloned()));
        shape(&item.children, Some(&item.id), out);
    }
}

/**
 * Moves item `id` (with its children) to `place` of item `target`, and
 * says whether the tree changed: not for an unknown id, a target under the
 * item, an unloaded lazy folder, or a place the item is already in.
 */
pub(super) fn move_item(
    items: &mut Vec<TreeItem>,
    id: &str,
    target: &str,
    place: DropPlace,
) -> bool {
    let Some(moving) = find(items, id) else {
        return false;
    };
    let Some(destination) = find(items, target) else {
        return false;
    };
    if contains(moving, target)
        || (place == DropPlace::Into && destination.lazy && destination.children.is_empty())
    {
        return false;
    }
    let mut before = Vec::new();
    shape(items, None, &mut before);
    let Some(item) = take(items, id) else {
        return false;
    };
    let mut slot = Some(item);
    insert(items, target, place, &mut slot);
    if let Some(item) = slot {
        // Cannot happen, but never lose the item.
        items.push(item);
        return false;
    }
    let mut after = Vec::new();
    shape(items, None, &mut after);
    before != after
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, children: Vec<TreeItem>) -> TreeItem {
        TreeItem::new(id.to_string(), id.to_string()).children(children)
    }

    /// a, b (b1, b2 (b2x)), c
    fn tree() -> Vec<TreeItem> {
        vec![
            item("a", vec![]),
            item(
                "b",
                vec![item("b1", vec![]), item("b2", vec![item("b2x", vec![])])],
            ),
            item("c", vec![]),
        ]
    }

    fn describe(items: &[TreeItem]) -> String {
        items
            .iter()
            .map(|i| {
                if i.children.is_empty() {
                    i.id.to_string()
                } else {
                    format!("{}({})", i.id, describe(&i.children))
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn items_move_among_siblings() {
        let mut items = tree();
        assert!(move_item(&mut items, "a", "c", DropPlace::After));
        assert_eq!(describe(&items), "b(b1 b2(b2x)) c a");
        assert!(move_item(&mut items, "a", "b", DropPlace::Before));
        assert_eq!(describe(&items), "a b(b1 b2(b2x)) c");
    }

    #[test]
    fn items_move_into_and_out_of_folders() {
        let mut items = tree();
        assert!(move_item(&mut items, "a", "b2", DropPlace::Into));
        assert_eq!(describe(&items), "b(b1 b2(b2x a)) c");
        assert!(
            move_item(&mut items, "b2x", "c", DropPlace::After),
            "out to the top level"
        );
        assert_eq!(describe(&items), "b(b1 b2(a)) c b2x");
        assert!(
            move_item(&mut items, "b2", "c", DropPlace::Before),
            "a folder takes its children along"
        );
        assert_eq!(describe(&items), "b(b1) b2(a) c b2x");
    }

    #[test]
    fn a_leaf_can_go_into_a_leaf() {
        let mut items = tree();
        assert!(move_item(&mut items, "a", "c", DropPlace::Into));
        assert_eq!(describe(&items), "b(b1 b2(b2x)) c(a)");
    }

    #[test]
    fn nothing_moves_into_itself_or_its_descendants() {
        let mut items = tree();
        let before = describe(&items);
        assert!(!move_item(&mut items, "b", "b", DropPlace::Into));
        assert!(!move_item(&mut items, "b", "b2x", DropPlace::Into));
        assert!(!move_item(&mut items, "b", "b1", DropPlace::Before));
        assert!(!move_item(&mut items, "b2", "b2x", DropPlace::After));
        assert_eq!(describe(&items), before);
    }

    #[test]
    fn moves_that_change_nothing_are_refused() {
        let mut items = tree();
        let before = describe(&items);
        assert!(
            !move_item(&mut items, "a", "b", DropPlace::Before),
            "already there"
        );
        assert!(!move_item(&mut items, "c", "b", DropPlace::After));
        assert_eq!(describe(&items), before);
    }

    #[test]
    fn moving_to_the_end_of_its_own_parent_is_a_move() {
        let mut items = tree();
        assert!(move_item(&mut items, "b1", "b", DropPlace::Into));
        assert_eq!(describe(&items), "a b(b2(b2x) b1) c");
        assert!(
            !move_item(&mut items, "b1", "b", DropPlace::Into),
            "now it is last already"
        );
    }

    #[test]
    fn unknown_ids_and_unloaded_folders_are_refused() {
        let mut items = tree();
        items.push(TreeItem::new("lazy", "lazy").lazy());
        let before = describe(&items);
        assert!(!move_item(&mut items, "nope", "a", DropPlace::After));
        assert!(!move_item(&mut items, "a", "nope", DropPlace::After));
        assert!(
            !move_item(&mut items, "a", "lazy", DropPlace::Into),
            "its children have not arrived"
        );
        assert!(
            move_item(&mut items, "a", "lazy", DropPlace::After),
            "beside it is fine"
        );
        assert_ne!(describe(&items), before);
    }
}
