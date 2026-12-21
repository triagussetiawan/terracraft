use crate::project::Project;
use std::collections::VecDeque;

/// Bounded snapshot-based undo/redo history stack.
pub struct HistoryStack {
    max_steps: usize,
    undo_stack: VecDeque<Project>,
    redo_stack: VecDeque<Project>,
}

impl HistoryStack {
    pub fn new(max_steps: usize) -> Self {
        Self {
            max_steps: max_steps.max(1),
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
        }
    }

    pub fn push(&mut self, prev: Project, _next: Project) {
        if self.undo_stack.len() >= self.max_steps {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(prev);
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, current: Project) -> Option<Project> {
        let prev = self.undo_stack.pop_back()?;
        if self.redo_stack.len() >= self.max_steps {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(current);
        Some(prev)
    }

    pub fn redo(&mut self, current: Project) -> Option<Project> {
        let next = self.redo_stack.pop_back()?;
        if self.undo_stack.len() >= self.max_steps {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(current);
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }
}
