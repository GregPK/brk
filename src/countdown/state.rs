use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakScreenState {
    pub timer: Option<Duration>,
    pub condition: Option<ConditionLine>,
    pub webhook_progress: Option<u8>,
    pub activity: Option<ActivityLine>,
    pub reduced_motion: bool,
    pub input_locked: bool,
    pub escape_key: Option<String>,
    pub flash: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionLine {
    pub text: String,
    pub highlight: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityLine {
    pub text: String,
    pub highlight: Option<String>,
}

impl ConditionLine {
    pub fn from_payload(payload: &str) -> Option<Self> {
        Self::from_action(&humanize_payload(payload))
    }

    pub fn from_action(action: &str) -> Option<Self> {
        let action = action.trim();
        if action.is_empty() {
            return None;
        }

        let action = sentence_fragment(action);
        let punctuation = if action.ends_with(['.', '!', '?']) {
            ""
        } else {
            "."
        };
        Some(Self {
            text: format!("Break will end when you {action}{punctuation}"),
            highlight: Some(action),
        })
    }
}

impl ActivityLine {
    pub fn from_suggestion(suggestion: &str) -> Option<Self> {
        let suggestion = suggestion.trim();
        if suggestion.is_empty() {
            return None;
        }
        Some(Self {
            text: format!("Consider doing: {suggestion}"),
            highlight: Some(suggestion.to_string()),
        })
    }
}

fn sentence_fragment(value: &str) -> String {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest = chars.as_str();

    // Lowercase ordinary leading words so they read naturally after
    // "when you", while leaving acronyms such as "HTTP".
    if first.is_uppercase() && rest.chars().next().is_some_and(char::is_lowercase) {
        format!("{}{}", first.to_lowercase(), rest)
    } else {
        value.to_string()
    }
}

fn humanize_payload(value: &str) -> String {
    let characters: Vec<char> = value.trim().chars().collect();
    let mut output = String::new();
    let mut pending_space = false;

    for (index, character) in characters.iter().copied().enumerate() {
        if character == '-' || character == '_' || character.is_whitespace() {
            pending_space = !output.is_empty();
            continue;
        }

        let previous = index.checked_sub(1).and_then(|index| characters.get(index));
        let next = characters.get(index + 1);
        let camel_boundary = character.is_uppercase()
            && (previous.is_some_and(|value| value.is_lowercase() || value.is_ascii_digit())
                || (previous.is_some_and(|value| value.is_uppercase())
                    && next.is_some_and(|value| value.is_lowercase())));
        if (pending_space || camel_boundary) && !output.ends_with(' ') {
            output.push(' ');
        }
        output.extend(character.to_lowercase());
        pending_space = false;
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_wraps_and_highlights_action() {
        let condition = ConditionLine::from_action("Go outside").unwrap();
        assert_eq!(condition.text, "Break will end when you go outside.");
        assert_eq!(condition.highlight.as_deref(), Some("go outside"));
    }

    #[test]
    fn payload_is_humanized_for_the_condition() {
        let condition = ConditionLine::from_payload("go-outside_now").unwrap();
        assert_eq!(condition.text, "Break will end when you go outside now.");
        assert_eq!(condition.highlight.as_deref(), Some("go outside now"));

        let condition = ConditionLine::from_payload("takeScreenBreak").unwrap();
        assert_eq!(condition.text, "Break will end when you take screen break.");
    }

    #[test]
    fn condition_preserves_existing_punctuation() {
        let condition = ConditionLine::from_action("stretch!").unwrap();
        assert_eq!(condition.text, "Break will end when you stretch!");
    }

    #[test]
    fn blank_lines_are_absent() {
        assert!(ConditionLine::from_action("  ").is_none());
        assert!(ConditionLine::from_payload("_-_ ").is_none());
        assert!(ActivityLine::from_suggestion("\n").is_none());
    }
}
