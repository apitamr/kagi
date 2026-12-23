//! Back and Forward between a workspace's tabs, as a browser's.

use crate::Steps;

/// The tabs visited before and after the one in front.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabTrail {
    steps: Steps<String>,
    current: Option<String>,
}

impl TabTrail {
    /// `id` came to the front; a new visit drops what Forward held.
    pub fn visit(&mut self, id: &str) {
        if self.current.as_deref() == Some(id) {
            return;
        }
        match self.current.replace(id.to_owned()) {
            Some(current) => self.steps.left(current),
            /*
             * The tab in front closed and this one, visited before it,
             * took its place: it is no step back from itself.
             */
            None => self.steps.arrived(id),
        }
    }

    /// The last tab visited before the one in front that `open` says is open; it becomes the one in front.
    pub fn back(&mut self, open: impl Fn(&str) -> bool) -> Option<String> {
        let id = self.steps.back_where(self.current.clone(), |id| open(id))?;
        self.current = Some(id.clone());
        Some(id)
    }

    /// The tab to go forward to, the reverse of [`Self::back`].
    pub fn forward(&mut self, open: impl Fn(&str) -> bool) -> Option<String> {
        let id = self
            .steps
            .forward_where(self.current.clone(), |id| open(id))?;
        self.current = Some(id.clone());
        Some(id)
    }

    /// Keeps only the tabs `open` says are open, so a closed tab's id, which a new tab may take, is never gone back to.
    pub fn retain(&mut self, open: impl Fn(&str) -> bool) {
        self.steps.retain(|id| open(id));
        if self.current.as_deref().is_some_and(|id| !open(id)) {
            self.current = None;
        }
    }

    /// Whether [`Self::back`] would go somewhere.
    #[must_use]
    pub fn can_go_back(&self, open: impl Fn(&str) -> bool) -> bool {
        self.steps.can_go_back_where(|id| open(id))
    }

    /// Whether [`Self::forward`] would go somewhere.
    #[must_use]
    pub fn can_go_forward(&self, open: impl Fn(&str) -> bool) -> bool {
        self.steps.can_go_forward_where(|id| open(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::STEPS_KEPT;

    fn all(_: &str) -> bool {
        true
    }

    fn visited(ids: &[&str]) -> TabTrail {
        let mut trail = TabTrail::default();
        for id in ids {
            trail.visit(id);
        }
        trail
    }

    #[test]
    fn back_and_forward_walk_the_visits() {
        let mut trail = visited(&["a", "b", "c"]);
        assert_eq!(trail.back(all).as_deref(), Some("b"));
        assert_eq!(trail.back(all).as_deref(), Some("a"));
        assert_eq!(trail.back(all), None);
        assert_eq!(trail.forward(all).as_deref(), Some("b"));
        assert_eq!(trail.forward(all).as_deref(), Some("c"));
        assert_eq!(trail.forward(all), None);
    }

    #[test]
    fn a_new_visit_drops_forward_and_the_front_tab_counts_once() {
        let mut trail = visited(&["a", "b", "b"]);
        assert_eq!(trail.back(all).as_deref(), Some("a"));
        trail.visit("a");
        trail.visit("c");
        assert!(!trail.can_go_forward(all));
        assert_eq!(trail.back(all).as_deref(), Some("a"));
    }

    #[test]
    fn closed_tabs_are_skipped() {
        let mut trail = visited(&["a", "b", "c"]);
        let open = |id: &str| id != "b";
        assert!(trail.can_go_back(open));
        assert_eq!(trail.back(open).as_deref(), Some("a"));
        assert_eq!(trail.forward(open).as_deref(), Some("c"));
        let none = |_: &str| false;
        assert!(!trail.can_go_back(none));
        assert_eq!(trail.back(none), None);
    }

    #[test]
    fn a_closed_tab_is_forgotten_though_its_id_comes_back() {
        let mut trail = visited(&["query-1", "users"]);
        trail.retain(|id| id != "query-1");
        assert!(!trail.can_go_back(all));
        assert_eq!(trail.back(all), None);
        trail.retain(|_| false);
        trail.visit("query-1");
        assert!(!trail.can_go_back(all), "the closed tab in front went too");
    }

    #[test]
    fn closing_the_front_tab_makes_back_reach_the_one_before() {
        let mut trail = visited(&["a", "b", "c"]);
        trail.retain(|id| id != "c");
        trail.visit("b");
        assert_eq!(trail.back(all).as_deref(), Some("a"));
    }

    #[test]
    fn it_remembers_a_limited_number() {
        let ids: Vec<String> = (0..STEPS_KEPT + 10).map(|n| n.to_string()).collect();
        let mut trail = TabTrail::default();
        for id in &ids {
            trail.visit(id);
        }
        let mut steps = 0;
        while trail.back(all).is_some() {
            steps += 1;
        }
        assert_eq!(steps, STEPS_KEPT);
    }

    #[test]
    fn an_empty_trail_goes_nowhere() {
        let mut trail = TabTrail::default();
        assert!(!trail.can_go_back(all) && !trail.can_go_forward(all));
        assert_eq!(trail.back(all), None);
        assert_eq!(trail.forward(all), None);
    }
}
