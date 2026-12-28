//! Only add zero-width SGR sequences; never alter the editable command.
use super::{Live, MAX_BYTES};
use rustyline::highlight::Highlighter;
use std::borrow::Cow;

impl Highlighter for Live {
    fn highlight_char(&self, line: &str, _: usize, _: bool) -> bool {
        self.color && line.len() <= MAX_BYTES
    }
    fn highlight<'l>(&self, line: &'l str, _: usize) -> Cow<'l, str> {
        if !self.color
            || line.len() > MAX_BYTES
            || line.chars().any(|c| c.is_control() && c != '\n')
        {
            return Cow::Borrowed(line);
        }
        let mut output = String::with_capacity(line.len());
        let mut quote = None;
        let mut escape = false;
        let mut color = "";
        let mut command = true;
        for c in line.chars() {
            let next = if escape {
                escape = false;
                color
            } else if c == '\\' && quote != Some('\'') {
                escape = true;
                color
            } else if let Some(delimiter) = quote {
                if c == delimiter {
                    quote = None;
                }
                "32"
            } else if matches!(c, '\'' | '"') {
                quote = Some(c);
                "32"
            } else if matches!(c, '|' | '&' | '<' | '>') {
                command = matches!(c, '|' | '&');
                "35"
            } else if c.is_whitespace() {
                if c == '\n' {
                    command = true;
                } else if !color.is_empty() && color != "35" {
                    command = false;
                }
                ""
            } else if command {
                "36"
            } else {
                ""
            };
            if next != color {
                if !color.is_empty() {
                    output.push_str("\x1b[0m");
                }
                if !next.is_empty() {
                    output.push_str("\x1b[");
                    output.push_str(next);
                    output.push('m');
                }
                color = next;
            }
            output.push(c);
        }
        if !color.is_empty() {
            output.push_str("\x1b[0m");
        }
        Cow::Owned(output)
    }
}

#[test]
fn sgr_preserves_quoted_operators_and_unicode() {
    let mut live = Live::default();
    let line = "  echo '犬 | 猫' | cat\necho \\\u{7c} > log";
    assert_eq!(live.highlight(line, 0), line);
    live.color = true;
    let shown = live.highlight(line, 0);
    assert!(shown.contains("\x1b[32m'犬 | 猫'\x1b[0m"));
    assert_eq!(shown.matches("\x1b[35m").count(), 2);
    let plain = ["0", "32", "35", "36"]
        .iter()
        .fold(shown.into_owned(), |s, code| {
            s.replace(&format!("\x1b[{code}m"), "")
        });
    assert_eq!(plain, line);
}
