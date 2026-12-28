//! The queue a release waits in until each item is approved.

/// What was answered for an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Approved,
    Rejected(String),
    Later,
}

/// One thing that changed and needs an answer.
pub struct Item {
    pub name: String,
    pub answer: Option<Answer>,
}

/// What came of a queue: how many items were approved, and which were not.
pub struct ApprovalReport {
    pub approved: usize,
    pub waiting: Vec<String>,
}

/// A queue of items to approve, reject or leave for later.
pub struct ApprovalQueue {
    items: Vec<Item>,
}

impl ApprovalQueue {
    /// A queue of `names`, none of them answered.
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        let item = |name| Item { name, answer: None };
        Self {
            items: names.into_iter().map(item).collect(),
        }
    }

    /// Answer the item called `name`; false when there is none.
    pub fn answer(&mut self, name: &str, answer: Answer) -> bool {
        let item = self.items.iter_mut().find(|item| item.name == name);
        item.map(|item| item.answer = Some(answer)).is_some()
    }

    /// Whether everything is approved.
    pub fn is_ready(&self) -> bool {
        self.report().waiting.is_empty()
    }

    /// What came of the queue so far.
    pub fn report(&self) -> ApprovalReport {
        let approved = |item: &&Item| item.answer == Some(Answer::Approved);
        ApprovalReport {
            approved: self.items.iter().filter(approved).count(),
            waiting: (self.items.iter())
                .filter(|item| !approved(item))
                .map(|item| item.name.clone())
                .collect(),
        }
    }
}
