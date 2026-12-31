//! Makes another program's text safe to put in a terminal or a CI log.

/// `text` without control characters other than newline and tab, keeping colour sequences, and with CI workflow
/// commands (`::name::`, `##[name]`) broken so a log runner does not obey them.
pub fn terminal_safe(text: &str) -> String {
    let lines: Vec<String> = text.split('\n').map(safe_line).collect();
    lines.join("\n")
}

fn safe_line(line: &str) -> String {
    let mut safe = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.next() {
                // A control sequence ends at its first byte in `@`..=`~`; only `m` (colour) is kept.
                Some('[') => {
                    let mut parameters = String::new();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            if next == 'm' && parameters.chars().all(|p| p.is_ascii_digit() || p == ';') {
                                safe.push_str("\u{1b}[");
                                safe.push_str(&parameters);
                                safe.push('m');
                            }
                            break;
                        }
                        parameters.push(next);
                    }
                }
                // A string sequence (window title, hyperlink) ends at BEL or ESC `\`.
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' || (next == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c == '\t' || !c.is_control() {
            safe.push(c);
        }
    }
    // The runner obeys `::` after leading whitespace, and `##[` anywhere in a line.
    let indent = safe.len() - safe.trim_start().len();
    if safe[indent..].starts_with("::") {
        safe.insert(indent + 1, ' ');
    }
    safe.replace("##[", "## [")
}

#[cfg(test)]
mod tests;
