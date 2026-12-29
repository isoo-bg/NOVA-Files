#[derive(Debug, Clone)]
pub struct NavHistory {
    entries: Vec<String>,
    index: usize,
}

impl NavHistory {
    pub fn new(initial: String) -> Self {
        Self { entries: vec![initial], index: 0 }
    }

    pub fn current(&self) -> &str {
        &self.entries[self.index]
    }

    pub fn push(&mut self, location: String) {
        if self.current() == location {
            return;
        }
        self.entries.truncate(self.index + 1);
        self.entries.push(location);
        self.index = self.entries.len() - 1;
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }

    pub fn go_back(&mut self) -> Option<String> {
        if self.can_go_back() {
            self.index -= 1;
            Some(self.entries[self.index].clone())
        } else {
            None
        }
    }

    pub fn go_forward(&mut self) -> Option<String> {
        if self.can_go_forward() {
            self.index += 1;
            Some(self.entries[self.index].clone())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_forward_and_branch_truncate() {
        let mut h = NavHistory::new("/a".into());
        h.push("/b".into());
        h.push("/c".into());
        assert_eq!(h.go_back().unwrap(), "/b");
        h.push("/d".into());
        assert!(!h.can_go_forward());
        assert_eq!(h.current(), "/d");
    }
}
