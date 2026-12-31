use anyhow::{Result, ensure};

pub const MAX_NICKNAME_CHARS: usize = 32;

/// Trims a nickname and checks it against the rules, returning the trimmed form.
///
/// Uniqueness is the server's job, since only it knows who is connected.
pub fn validate_nickname(raw: &str) -> Result<&str> {
    let nickname = raw.trim();
    ensure!(!nickname.is_empty(), "nickname is empty");
    ensure!(
        nickname.chars().count() <= MAX_NICKNAME_CHARS,
        "nickname is longer than {MAX_NICKNAME_CHARS} characters"
    );
    ensure!(
        !nickname.chars().any(char::is_control),
        "nickname contains control characters"
    );
    Ok(nickname)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_accepts() {
        assert_eq!(validate_nickname("  tim \n").unwrap(), "tim");
        assert_eq!(validate_nickname("tim z").unwrap(), "tim z");
    }

    #[test]
    fn rejects_empty() {
        assert!(validate_nickname("").is_err());
        assert!(validate_nickname(" \t ").is_err());
    }

    #[test]
    fn limits_characters_not_bytes() {
        let longest = "é".repeat(MAX_NICKNAME_CHARS);
        assert_eq!(validate_nickname(&longest).unwrap(), longest);
        assert!(validate_nickname(&format!("{longest}é")).is_err());
    }

    #[test]
    fn rejects_control_characters() {
        assert!(validate_nickname("ti\x1b[31mm").is_err());
        assert!(validate_nickname("ti\nm").is_err());
    }
}
