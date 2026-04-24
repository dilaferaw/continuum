use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Show {
    pub id: Option<i64>,
    pub title: String,
    pub normalized_title: String,
    pub poster_path: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Show {
    pub fn new(title: String) -> Self {
        let normalized_title = normalize_title(&title);
        let now = chrono::Utc::now().timestamp();
        Self {
            id: None,
            title,
            normalized_title,
            poster_path: None,
            created_at: now,
            updated_at: now,
        }
    }
}

pub fn normalize_title(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_normalize_title() {
        assert_eq!(normalize_title("Adventure Time"), "adventuretime");
        assert_eq!(normalize_title("The Office (US)"), "theofficeus");
        assert_eq!(normalize_title("Breaking Bad"), "breakingbad");
    }
}
