//! Back and Forward within one place, as a browser steps through a page's history.

/// How many steps back are kept.
pub const STEPS_KEPT: usize = 50;

/// The places left behind and those Back stepped away from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps<T> {
    back: Vec<T>,
    forward: Vec<T>,
}

impl<T> Default for Steps<T> {
    fn default() -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
}

impl<T: PartialEq> Steps<T> {
    /// A new step was taken away from `from`; what Forward held is gone.
    pub fn left(&mut self, from: T) {
        self.forward.clear();
        if self.back.last() == Some(&from) {
            return;
        }
        self.back.push(from);
        if self.back.len() > STEPS_KEPT {
            self.back.remove(0);
        }
    }

    /// Arrived at `at` without leaving a place behind: Back mustn't lead to `at` itself, and Forward is gone.
    pub fn arrived<Q: PartialEq<T> + ?Sized>(&mut self, at: &Q) {
        self.forward.clear();
        if self.back.last().is_some_and(|last| at == last) {
            self.back.pop();
        }
    }

    /// The place before `here`, `here` kept for Forward.
    pub fn back(&mut self, here: T) -> Option<T> {
        self.back_where(Some(here), |_| true)
    }

    /// The place Back left, `here` kept for Back.
    pub fn forward(&mut self, here: T) -> Option<T> {
        self.forward_where(Some(here), |_| true)
    }

    /// The last place before `here` that `keep` still takes, dropping the others on the way.
    pub fn back_where(&mut self, here: Option<T>, keep: impl Fn(&T) -> bool) -> Option<T> {
        self.step(true, here, &keep)
    }

    /// The reverse of [`Self::back_where`].
    pub fn forward_where(&mut self, here: Option<T>, keep: impl Fn(&T) -> bool) -> Option<T> {
        self.step(false, here, &keep)
    }

    fn step(&mut self, backwards: bool, here: Option<T>, keep: &impl Fn(&T) -> bool) -> Option<T> {
        let (from, to) = if backwards {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        let place = take_kept(from, keep)?;
        to.extend(here);
        Some(place)
    }

    /// Keeps only the places `keep` takes, either way.
    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.back.retain(&keep);
        self.forward.retain(&keep);
    }

    /// Whether Back has a place to go to.
    #[must_use]
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Whether Forward has a place to go to.
    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Whether Back has a place `keep` takes.
    #[must_use]
    pub fn can_go_back_where(&self, keep: impl Fn(&T) -> bool) -> bool {
        self.back.iter().any(keep)
    }

    /// Whether Forward has a place `keep` takes.
    #[must_use]
    pub fn can_go_forward_where(&self, keep: impl Fn(&T) -> bool) -> bool {
        self.forward.iter().any(keep)
    }
}

fn take_kept<T>(stack: &mut Vec<T>, keep: &impl Fn(&T) -> bool) -> Option<T> {
    while let Some(place) = stack.pop() {
        if keep(&place) {
            return Some(place);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_back_and_forward_as_a_browser_does() {
        let mut steps = Steps::default();
        assert_eq!(steps.back(1), None, "nowhere yet");
        steps.left(1);
        steps.left(2);
        assert_eq!(steps.back(3), Some(2));
        assert_eq!(steps.back(2), Some(1));
        assert!(!steps.can_go_back());
        assert_eq!(steps.forward(1), Some(2));
        steps.left(2);
        assert!(!steps.can_go_forward());
        assert_eq!(steps.back(4), Some(2));
    }

    #[test]
    fn keeps_a_bounded_history_without_repeats() {
        let mut steps = Steps::default();
        steps.left(0);
        steps.left(0);
        assert_eq!(steps.back(1), Some(0));
        assert!(!steps.can_go_back(), "the same place once");
        for at in 0..STEPS_KEPT + 10 {
            steps.left(at);
        }
        let mut count = 0;
        let mut here = usize::MAX;
        while let Some(to) = steps.back(here) {
            here = to;
            count += 1;
        }
        assert_eq!(count, STEPS_KEPT);
        assert_eq!(here, 10, "the oldest dropped first");
    }
}
