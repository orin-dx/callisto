use similar::{ChangeTag, TextDiff};

pub fn render_unified_diff(old_text: &str, new_text: &str, header: &str) -> String {
    let mut out = format!("\x1b[1m--- {header} (original)\n+++ {header} (proposed)\x1b[0m\n");
    let diff = TextDiff::from_lines(old_text, new_text);
    for hunk in diff.unified_diff().context_radius(3).iter_hunks() {
        out.push_str(&format!("\x1b[36m{}\x1b[0m\n", hunk.header()));
        for change in hunk.iter_changes() {
            let line = change.as_str().unwrap_or("");
            match change.tag() {
                ChangeTag::Delete => out.push_str(&format!("\x1b[31m-{line}\x1b[0m")),
                ChangeTag::Insert => out.push_str(&format!("\x1b[32m+{line}\x1b[0m")),
                ChangeTag::Equal => out.push_str(&format!(" {line}")),
            }
            if change.missing_newline() {
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
