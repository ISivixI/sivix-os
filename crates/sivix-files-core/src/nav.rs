//! Back / forward history.

use std::path::{Path, PathBuf};

#[derive(Default, Debug)]
pub struct History {
    stack: Vec<PathBuf>,
    at: usize,
}

impl History {
    pub fn new(start: PathBuf) -> Self {
        Self {
            stack: vec![start],
            at: 0,
        }
    }

    pub fn current(&self) -> &Path {
        &self.stack[self.at]
    }

    /// Visit a new place. Going to where we already are is a no-op; going somewhere new
    /// drops the "forward" entries, like a browser.
    pub fn push(&mut self, p: PathBuf) {
        if self.stack[self.at] == p {
            return;
        }
        self.stack.truncate(self.at + 1);
        self.stack.push(p);
        self.at += 1;
    }

    pub fn can_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_forward(&self) -> bool {
        self.at + 1 < self.stack.len()
    }

    pub fn back(&mut self) -> Option<&Path> {
        if !self.can_back() {
            return None;
        }
        self.at -= 1;
        Some(&self.stack[self.at])
    }

    pub fn forward(&mut self) -> Option<&Path> {
        if !self.can_forward() {
            return None;
        }
        self.at += 1;
        Some(&self.stack[self.at])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward() {
        let mut h = History::new("/a".into());
        assert!(!h.can_back() && !h.can_forward());
        h.push("/a/b".into());
        h.push("/a/b/c".into());
        h.push("/a/b/c".into()); // same place: ignored
        assert_eq!(h.back().unwrap(), Path::new("/a/b"));
        assert_eq!(h.back().unwrap(), Path::new("/a"));
        assert!(h.back().is_none());
        assert_eq!(h.forward().unwrap(), Path::new("/a/b"));
        // A new destination drops what was "forward".
        h.push("/x".into());
        assert!(!h.can_forward());
        assert_eq!(h.current(), Path::new("/x"));
        assert_eq!(h.back().unwrap(), Path::new("/a/b"));
    }
}
