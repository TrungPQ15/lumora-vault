//! Prompt building and citation handling for answers grounded in documents.

use std::collections::BTreeSet;

use crate::llm::ChatMessage;
use crate::model::Citation;

/// Longest excerpt shown for a citation, in characters.
const EXCERPT_CHARS: usize = 320;

/// Instructions for answers grounded in the user's documents.
pub const GROUNDED_SYSTEM_PROMPT: &str = "\
You are Lumora Vault, a private assistant that runs entirely on the user's computer.
Answer the question using only the numbered sources below. After each fact, cite its
source in square brackets, like [1] or [2][3]. If the sources do not contain the
answer, say so plainly and suggest what document could help. Never invent sources.
Answer in the same language as the question.";

/// Instructions when no collection is selected.
pub const GENERAL_SYSTEM_PROMPT: &str = "\
You are Lumora Vault, a private assistant that runs entirely on the user's computer.
Answer clearly and concisely, in the same language as the question. If you are not
sure, say so.";

/// A retrieved chunk with the document it came from.
#[derive(Debug, Clone)]
pub struct Source {
    pub document_id: String,
    pub title: String,
    pub path: String,
    pub text: String,
    pub score: f32,
}

/// The numbered source list placed in the system prompt.
pub fn format_sources(sources: &[Source]) -> String {
    let mut out = String::new();
    for (i, source) in sources.iter().enumerate() {
        out.push_str(&format!(
            "\n[{}] {}\n{}\n",
            i + 1,
            source.title,
            source.text.trim()
        ));
    }
    out
}

/// Messages for a grounded answer: instructions with sources, history, question.
pub fn build_messages(
    sources: &[Source],
    history: &[ChatMessage],
    question: &str,
    grounded: bool,
) -> Vec<ChatMessage> {
    let system = if grounded {
        if sources.is_empty() {
            format!("{GROUNDED_SYSTEM_PROMPT}\n\nSources: none were found for this question.")
        } else {
            format!(
                "{GROUNDED_SYSTEM_PROMPT}\n\nSources:{}",
                format_sources(sources)
            )
        }
    } else {
        GENERAL_SYSTEM_PROMPT.to_owned()
    };
    let mut messages = Vec::with_capacity(history.len() + 2);
    messages.push(ChatMessage::system(system));
    messages.extend(history.iter().cloned());
    messages.push(ChatMessage::user(question));
    messages
}

/// Source numbers the answer cites, e.g. `[2]` and `[1][3]`.
pub fn cited_indices(answer: &str, source_count: usize) -> BTreeSet<u32> {
    let mut cited = BTreeSet::new();
    let bytes = answer.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            let digits: String = answer[i + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let close = i + 1 + digits.len();
            if !digits.is_empty()
                && bytes.get(close) == Some(&b']')
                && let Ok(n) = digits.parse::<u32>()
                && n >= 1
                && (n as usize) <= source_count
            {
                cited.insert(n);
            }
        }
        i += 1;
    }
    cited
}

/// Citations to show with an answer: the cited sources, or all sources when
/// the model cited none (so the user can still check where it looked).
pub fn citations_for(answer: &str, sources: &[Source]) -> Vec<Citation> {
    let cited = cited_indices(answer, sources.len());
    sources
        .iter()
        .enumerate()
        .map(|(i, s)| (i as u32 + 1, s))
        .filter(|(n, _)| cited.is_empty() || cited.contains(n))
        .map(|(index, s)| Citation {
            index,
            document_id: s.document_id.clone(),
            title: s.title.clone(),
            path: s.path.clone(),
            excerpt: excerpt(&s.text),
            score: s.score,
        })
        .collect()
}

fn excerpt(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= EXCERPT_CHARS {
        text
    } else {
        let cut: String = text.chars().take(EXCERPT_CHARS).collect();
        format!("{}…", cut.trim_end())
    }
}

/// A short conversation title from the first question.
pub fn title_from(question: &str) -> String {
    let line = question.lines().next().unwrap_or_default().trim();
    let title: String = line.chars().take(60).collect();
    if title.is_empty() {
        "New conversation".into()
    } else if line.chars().count() > 60 {
        format!("{}…", title.trim_end())
    } else {
        title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(title: &str, text: &str) -> Source {
        Source {
            document_id: format!("doc-{title}"),
            title: title.into(),
            path: format!("/docs/{title}.md"),
            text: text.into(),
            score: 0.9,
        }
    }

    #[test]
    fn finds_cited_source_numbers_within_range() {
        let cited = cited_indices("Paid in 30 days [2][1]. See [9] and [x] and [].", 3);
        assert_eq!(cited.into_iter().collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn keeps_only_cited_sources_or_all_when_none_cited() {
        let sources = vec![source("a", "alpha"), source("b", "beta")];
        let cited = citations_for("Beta it is [2].", &sources);
        assert_eq!(cited.len(), 1);
        assert_eq!(cited[0].index, 2);
        assert_eq!(cited[0].title, "b");
        assert_eq!(citations_for("No citation.", &sources).len(), 2);
    }

    #[test]
    fn builds_grounded_and_general_prompts() {
        let sources = vec![source("policy", "Refunds within 14 days.")];
        let messages = build_messages(&sources, &[], "Refund window?", true);
        assert_eq!(messages.len(), 2);
        assert!(messages[0].content.contains("[1] policy"));
        assert!(messages[0].content.contains("Refunds within 14 days."));

        let empty = build_messages(&[], &[], "Hi", true);
        assert!(empty[0].content.contains("none were found"));

        let general = build_messages(&[], &[ChatMessage::assistant("earlier")], "Hi", false);
        assert_eq!(general.len(), 3);
        assert_eq!(general[0].content, GENERAL_SYSTEM_PROMPT);
    }

    #[test]
    fn shortens_excerpts_and_titles() {
        let long = "word ".repeat(200);
        assert!(excerpt(&long).ends_with('…'));
        assert_eq!(title_from("  "), "New conversation");
        assert_eq!(title_from("Short question?"), "Short question?");
        assert!(title_from(&"x".repeat(80)).ends_with('…'));
    }
}
