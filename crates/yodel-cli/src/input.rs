//! Makes sense of what the user types.

use yodel_proto::validate_channel_name;

pub const HELP: &str = "\
* /channels       list the channels, and who is in them
* /join NAME      move to a channel
* /create NAME    create a channel
* /history        show earlier messages
* /help           show this
* //text          send /text as chat
* empty line      turn the mic on or off";

#[derive(Debug, PartialEq, Eq)]
pub enum Input<'a> {
    Chat(&'a str),
    ToggleMic,
    Channels,
    Join(String),
    Create(String),
    /// Show earlier messages.
    History,
    Help,
    /// Only spaces.
    Nothing,
    /// Explains what is wrong with the line.
    Invalid(String),
}

/// A line that looks like a command never becomes chat, so that a typo can't
/// end up in front of everyone.
pub fn parse(line: &str) -> Input<'_> {
    if line.is_empty() {
        return Input::ToggleMic;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Input::Nothing;
    }
    let Some(command) = trimmed.strip_prefix('/') else {
        return Input::Chat(line);
    };
    if command.starts_with('/') {
        return Input::Chat(command);
    }

    let (name, argument) = match command.split_once(char::is_whitespace) {
        Some((name, argument)) => (name, argument.trim()),
        None => (command, ""),
    };
    match (name, argument) {
        ("channels", "") => Input::Channels,
        ("history", "") => Input::History,
        ("help", "") => Input::Help,
        ("join", channel) if !channel.is_empty() => with_channel(channel, Input::Join),
        ("create", channel) if !channel.is_empty() => with_channel(channel, Input::Create),
        ("channels" | "history" | "help", _) => Input::Invalid(format!("usage: /{name}")),
        ("join" | "create", _) => Input::Invalid(format!("usage: /{name} NAME")),
        _ => Input::Invalid(format!(
            "unknown command /{name} (see /help, or start with // to send it as chat)"
        )),
    }
}

fn with_channel<'a>(raw: &str, input: impl FnOnce(String) -> Input<'a>) -> Input<'a> {
    // People will type channel names the way they are shown.
    match validate_channel_name(raw.strip_prefix('#').unwrap_or(raw)) {
        Ok(name) => input(name),
        Err(e) => Input::Invalid(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_lines_are_chat_exactly_as_typed() {
        for line in ["hi", "  hi  ", "a /join b", "#chess"] {
            assert_eq!(parse(line), Input::Chat(line));
        }
    }

    #[test]
    fn double_slash_escapes_a_command() {
        assert_eq!(parse("//join chess"), Input::Chat("/join chess"));
        assert_eq!(parse("//"), Input::Chat("/"));
        assert_eq!(parse("///"), Input::Chat("//"));
    }

    #[test]
    fn only_a_truly_empty_line_toggles_the_mic() {
        assert_eq!(parse(""), Input::ToggleMic);
        assert_eq!(parse("  \t"), Input::Nothing);
    }

    #[test]
    fn commands() {
        assert_eq!(parse("/channels"), Input::Channels);
        assert_eq!(parse("/history"), Input::History);
        assert_eq!(parse(" /help "), Input::Help);
        for line in ["/join chess", "/join   #Chess ", "/join\tCHESS"] {
            assert_eq!(parse(line), Input::Join("chess".into()), "{line}");
        }
        assert_eq!(parse("/create #Chess"), Input::Create("chess".into()));
    }

    #[test]
    fn mistakes_are_explained_and_never_sent() {
        for (line, expected) in [
            ("/jion chess", "unknown command /jion"),
            (" /jion", "unknown command /jion"),
            ("/", "unknown command /"),
            ("/JOIN chess", "unknown command /JOIN"),
            ("/home/tim", "unknown command /home/tim"),
            ("/join", "usage: /join NAME"),
            ("/create  ", "usage: /create NAME"),
            ("/channels please", "usage: /channels"),
            ("/history 50", "usage: /history"),
            ("/create two words", "spaces"),
            ("/join #", "empty"),
        ] {
            match parse(line) {
                Input::Invalid(reason) => assert!(reason.contains(expected), "{line}: {reason}"),
                other => panic!("{line}: {other:?}"),
            }
        }
    }
}
