/// Removes control characters, so remote text can't move the cursor, fake other
/// lines, or otherwise drive a terminal.
pub fn sanitize(text: &str) -> String {
    text.replace('\t', " ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_text_cannot_control_the_terminal() {
        assert_eq!(
            sanitize("a\x1b[2Jb\r\n* nova left\tx"),
            "a[2Jb* nova left x"
        );
        assert_eq!(sanitize("héllo 🎶"), "héllo 🎶");
    }
}
