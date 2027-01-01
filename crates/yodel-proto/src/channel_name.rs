use anyhow::{Result, ensure};

pub const MAX_CHANNEL_NAME_CHARS: usize = 32;

/// Trims and lowercases a channel name and checks it against the rules,
/// returning the final form.
///
/// Uniqueness is the server's job.
pub fn validate_channel_name(raw: &str) -> Result<String> {
    // Lowercasing can add characters, so it comes before the length check.
    let name = raw.trim().to_lowercase();
    ensure!(!name.is_empty(), "channel name is empty");
    ensure!(
        name.chars().count() <= MAX_CHANNEL_NAME_CHARS,
        "channel name is longer than {MAX_CHANNEL_NAME_CHARS} characters"
    );
    ensure!(
        !name.chars().any(char::is_whitespace),
        "channel name contains spaces"
    );
    ensure!(
        !name.chars().any(char::is_control),
        "channel name contains control characters"
    );
    ensure!(!name.contains('#'), "channel name contains #");
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_lowercases() {
        assert_eq!(validate_channel_name(" Chess \n").unwrap(), "chess");
        assert_eq!(validate_channel_name("ÉCHECS-2").unwrap(), "échecs-2");
    }

    #[test]
    fn rejects_bad_names() {
        for bad in ["", " \t ", "two words", "a\u{a0}b", "#chess", "a\x1b[2J"] {
            assert!(validate_channel_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn limits_characters_after_lowercasing() {
        let longest = "é".repeat(MAX_CHANNEL_NAME_CHARS);
        assert_eq!(validate_channel_name(&longest).unwrap(), longest);
        assert!(validate_channel_name(&format!("{longest}é")).is_err());
        // Each of these becomes two characters.
        assert!(validate_channel_name(&"İ".repeat(MAX_CHANNEL_NAME_CHARS)).is_err());
    }
}
