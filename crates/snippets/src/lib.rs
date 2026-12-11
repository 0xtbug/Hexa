//! Snippets (PRD T-6): saved commands with `{{name}}` placeholders, filled in
//! and typed into one or more sessions.

mod run;
mod view;

pub use run::{RunForm, RunFormSubmit, RunTarget};
pub use view::{SnippetsEvent, SnippetsView};

/// The `{{name}}` placeholders in `body`, each once, in order of first use.
/// Names are letters, digits, `_` and `-`; spaces inside the braces are
/// ignored. Anything else between braces is left as text.
pub fn variables(body: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (_, name) in placeholders(body) {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Replaces each placeholder with its value; one without a value stays as
/// written.
pub fn fill(body: &str, values: &[(String, String)]) -> String {
    let mut out = String::with_capacity(body.len());
    let mut last = 0;
    for (range, name) in placeholders(body) {
        if let Some((_, value)) = values.iter().find(|(n, _)| n == name) {
            out.push_str(&body[last..range.start]);
            out.push_str(value);
            last = range.end;
        }
    }
    out.push_str(&body[last..]);
    out
}

fn placeholders(body: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut rest = 0;
    while let Some(open) = body[rest..].find("{{").map(|i| i + rest) {
        let Some(close) = body[open + 2..].find("}}").map(|i| i + open + 2) else {
            break;
        };
        let name = body[open + 2..close].trim();
        let valid = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
        if valid {
            found.push((open..close + 2, name));
            rest = close + 2;
        } else {
            rest = open + 2;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_each_variable_once_in_order() {
        assert_eq!(
            variables("tail -n {{ lines }} {{path}} | grep {{pattern}} {{path}}"),
            vec!["lines", "path", "pattern"]
        );
        assert!(variables("echo ${HOME} {{}} {{ two words }} {{").is_empty());
    }

    #[test]
    fn fills_known_variables_and_keeps_the_rest() {
        let values = vec![
            ("path".to_string(), "/var/log/syslog".to_string()),
            ("lines".to_string(), "50".to_string()),
        ];
        assert_eq!(
            fill("tail -n {{ lines }} {{path}} {{other}}", &values),
            "tail -n 50 /var/log/syslog {{other}}"
        );
        // A value containing braces is not expanded again.
        let values = vec![
            ("a".to_string(), "{{b}}".to_string()),
            ("b".to_string(), "x".to_string()),
        ];
        assert_eq!(fill("{{a}}-{{b}}", &values), "{{b}}-x");
    }
}
