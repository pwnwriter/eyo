use crate::ui::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Plain,
    Keyword,
    String,
    Number,
    Function,
    Type,
    Attribute,
    Punct,
    Comment,
    Heading,
}

impl Class {
    pub fn color(self, t: &Theme) -> u32 {
        match self {
            Self::Plain => t.fg,
            Self::Keyword => t.purple,
            Self::String => t.green,
            Self::Number => t.orange,
            Self::Function | Self::Heading => t.blue,
            Self::Type => t.yellow,
            Self::Attribute => t.cyan,
            Self::Punct => t.punct,
            Self::Comment => t.muted,
        }
    }
}

#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "use", "mod", "impl", "struct", "enum", "trait", "match", "if",
    "else", "for", "while", "loop", "return", "def", "class", "import", "from", "const", "var",
    "function", "async", "await", "type", "interface", "package", "func", "static", "where",
    "export", "in", "with", "as", "try", "catch", "except", "raise", "throw", "new", "self",
    "this", "true", "false", "nil", "null", "None", "lambda", "yield", "inherit", "rec", "then",
    "do", "done", "fi", "elif", "case", "esac", "local", "echo",
];

const COMMENT_PREFIXES: &[&str] = &["//", "#", "--", ";", "/*", "* ", "<!--", "\"\"\""];

pub fn is_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    // `#[attr]` and `#!` are code, not comments.
    COMMENT_PREFIXES.iter().any(|p| trimmed.starts_with(p))
        && !trimmed.starts_with("#[")
        && !trimmed.starts_with("#!")
}

/// Whitespace-separated tokens with their tab-expanded starting column.
pub fn tokens(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut col = 0;
    let mut start = None;
    for (i, c) in line.char_indices() {
        if c.is_whitespace() {
            if let Some((s, sc)) = start.take() {
                out.push((sc, &line[s..i]));
            }
            col += if c == '\t' { 4 - col % 4 } else { 1 };
        } else {
            start.get_or_insert((i, col));
            col += 1;
        }
    }
    if let Some((s, sc)) = start {
        out.push((sc, &line[s..]));
    }
    out
}

pub fn classify(token: &str) -> Class {
    let word = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
    let first = token.chars().next().unwrap_or(' ');
    match first {
        '"' | '\'' | '`' => Class::String,
        '0'..='9' => Class::Number,
        '@' | '#' => Class::Attribute,
        _ if KEYWORDS.contains(&word) => Class::Keyword,
        _ if token.contains('(') && first.is_alphabetic() => Class::Function,
        _ if first.is_uppercase() => Class::Type,
        _ if word.is_empty() => Class::Punct,
        _ => Class::Plain,
    }
}

/// Classes for a prose (Markdown-ish) line: one class for the whole line.
pub fn prose(line: &str) -> Class {
    match line.trim_start().chars().next() {
        Some('#') => Class::Heading,
        Some('>') => Class::Comment,
        Some('`') => Class::String,
        Some('-' | '*' | '+') => Class::Punct,
        _ => Class::Plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenises_with_tabs() {
        assert_eq!(tokens("\tlet x"), [(4, "let"), (8, "x")]);
    }

    #[test]
    fn classes() {
        assert_eq!(classify("fn"), Class::Keyword);
        assert_eq!(classify("main()"), Class::Function);
        assert_eq!(classify("\"hi\""), Class::String);
        assert!(is_comment("  // note"));
        assert!(!is_comment("#[derive(Debug)]"));
    }
}
