use super::*;

#[test]
fn renders_header_with_original_and_proposed_labels() {
    let rendered = render_unified_diff("a\n", "a\n", "Cargo.toml");
    assert!(rendered.contains("--- Cargo.toml (original)"));
    assert!(rendered.contains("+++ Cargo.toml (proposed)"));
}

#[test]
fn renders_hunk_header_and_deleted_and_inserted_lines_with_distinct_markers() {
    let rendered = render_unified_diff("old line\n", "new line\n", "h");
    assert!(rendered.contains("@@ -1 +1 @@"), "got:\n{rendered}");
    assert!(rendered.contains("-old line"), "got:\n{rendered}");
    assert!(rendered.contains("+new line"), "got:\n{rendered}");
}

#[test]
fn equal_inputs_produce_only_the_header_with_no_hunks() {
    let rendered = render_unified_diff("same\n", "same\n", "h");
    let expected = "\x1b[1m--- h (original)\n+++ h (proposed)\x1b[0m\n";
    assert_eq!(rendered, expected);
}

#[test]
fn empty_inputs_produce_only_the_header() {
    let rendered = render_unified_diff("", "", "h");
    let expected = "\x1b[1m--- h (original)\n+++ h (proposed)\x1b[0m\n";
    assert_eq!(rendered, expected);
}

#[test]
fn trims_unchanged_lines_outside_context_radius() {
    let mut old_lines = String::new();
    let mut new_lines = String::new();
    for i in 1..=20 {
        old_lines.push_str(&format!("line {i}\n"));
        if i == 10 {
            new_lines.push_str("line 10 changed\n");
        } else {
            new_lines.push_str(&format!("line {i}\n"));
        }
    }
    let rendered = render_unified_diff(&old_lines, &new_lines, "CHANGELOG.md");
    assert!(rendered.contains("@@ -7,7 +7,7 @@"), "got:\n{rendered}");
    assert!(rendered.contains(" line 7\n"), "got:\n{rendered}");
    assert!(rendered.contains(" line 13\n"), "got:\n{rendered}");
    assert!(!rendered.contains(" line 1\n"), "got:\n{rendered}");
    assert!(!rendered.contains(" line 20\n"), "got:\n{rendered}");
}

#[test]
fn handles_lines_without_trailing_newline() {
    let rendered = render_unified_diff("a", "b", "file.txt");
    assert!(rendered.contains("-a\x1b[0m\n"), "got:\n{rendered}");
    assert!(rendered.contains("+b\x1b[0m\n"), "got:\n{rendered}");
}
