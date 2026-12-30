//! Local line discipline for a protected prompt. No secret goes into VT cells,
//! shell history, accessibility text or the PTY master.
use zeroize::{Zeroize, Zeroizing};

pub(crate) struct Login {
    pub name: String,
    pub editing_name: bool,
    secret: Zeroizing<String>,
}

impl Login {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            editing_name: name.is_empty(),
            // Reserve the protocol maximum before any secret bytes arrive.
            secret: Zeroizing::new(String::with_capacity(1024)),
        }
    }

    pub fn insert(&mut self, text: &str) -> bool {
        let (line, limit): (&mut String, usize) = if self.editing_name {
            (&mut self.name, 32)
        } else {
            (&mut self.secret, 1024)
        };
        if text.chars().any(char::is_control) || text.len() > limit - line.len() {
            return false;
        }
        line.push_str(text);
        true
    }

    pub fn backspace(&mut self) {
        if self.editing_name {
            self.name.pop();
        } else {
            self.secret.pop();
        }
    }

    pub fn clear_line(&mut self) {
        if self.editing_name {
            self.name.clear();
        }
        self.secret.zeroize();
    }

    pub fn change_field(&mut self) {
        self.secret.zeroize();
        self.editing_name = !self.editing_name || self.name.trim().is_empty();
    }

    pub fn password(&self) -> &[u8] {
        self.secret.as_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_edits_discard_secret_and_blank_names_cannot_submit() {
        let mut login = Login::new("local");
        assert!(login.insert("example"));
        login.change_field();
        assert!(login.editing_name);
        assert!(login.password().is_empty());
        login.clear_line();
        login.change_field();
        assert!(login.editing_name);
        assert!(login.insert("local"));
        login.change_field();
        assert!(!login.editing_name);
    }

    #[test]
    fn edits_use_characters_and_transport_limits_use_bytes() {
        let mut login = Login::new("");
        assert!(!login.insert(&"a".repeat(33)));
        assert!(login.insert("user"));
        login.change_field();
        assert!(login.insert("a文"));
        login.backspace();
        assert_eq!(login.password(), b"a");
        assert!(!login.insert("b\nc"));
        assert!(login.insert(&"x".repeat(1023)));
        assert!(!login.insert("y"));
        login.clear_line();
        assert!(login.password().is_empty());
        assert_eq!(login.name, "user");
    }
}
