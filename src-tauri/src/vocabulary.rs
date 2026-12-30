use regex::Regex;

#[derive(serde::Deserialize)]
pub struct Term {
    spelling: String,
    aliases: String,
}

#[derive(Clone, Default)]
pub struct Vocabulary {
    rules: Vec<(Regex, String)>,
}

impl Vocabulary {
    pub fn compile(terms: Vec<Term>) -> Result<(Self, String), String> {
        if terms.len() > 50 {
            return Err("Save up to 50 vocabulary terms.".into());
        }
        let mut rules = Vec::new();
        let mut hints = Vec::new();
        for term in terms {
            let spelling = term.spelling.trim();
            if spelling.is_empty()
                || spelling.chars().count() > 100
                || spelling.chars().any(char::is_control)
                || term.aliases.chars().count() > 300
            {
                return Err("Check the spelling and aliases for each vocabulary term.".into());
            }
            hints.push(spelling.to_owned());
            for alias in std::iter::once(spelling).chain(
                term.aliases
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                let pattern = alias
                    .split_whitespace()
                    .map(regex::escape)
                    .collect::<Vec<_>>()
                    .join(r"\s+");
                let re = Regex::new(&format!("(?i:{pattern})"))
                    .map_err(|_| "Invalid vocabulary phrase.")?;
                rules.push((re, spelling.to_owned()));
            }
        }
        Ok((Self { rules }, hints.join(", ").chars().take(200).collect()))
    }

    pub fn apply(&self, text: &str) -> String {
        if self.rules.is_empty() {
            return text.to_owned();
        }
        // Collect spans on the original transcript, so replacements cannot chain.
        let mut spans = Vec::new();
        let word_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '\'' | '’' | '-');
        for (re, replacement) in &self.rules {
            for hit in re.find_iter(text) {
                if !text[..hit.start()]
                    .chars()
                    .next_back()
                    .is_some_and(word_char)
                    && !text[hit.end()..].chars().next().is_some_and(word_char)
                {
                    spans.push((hit.start(), hit.end(), replacement));
                }
            }
        }
        spans.sort_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
        let mut result = String::new();
        let mut cursor = 0;
        for (start, end, replacement) in spans {
            if start < cursor {
                continue;
            }
            result.push_str(&text[cursor..start]);
            result.push_str(replacement);
            cursor = end;
        }
        result.push_str(&text[cursor..]);
        if result.len() > 8000 {
            text.to_owned()
        } else {
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rewrites_complete_phrases_without_chaining() {
        let (v, _) = Vocabulary::compile(vec![
            Term {
                spelling: "WinFlow".into(),
                aliases: "wind flow, wind".into(),
            },
            Term {
                spelling: "Wind".into(),
                aliases: "breeze".into(),
            },
            Term {
                spelling: "C++".into(),
                aliases: "see plus plus".into(),
            },
        ])
        .unwrap();
        assert_eq!(
            v.apply("Wind flow, windows, breeze, see plus plus."),
            "WinFlow, windows, Wind, C++."
        );
    }
}
