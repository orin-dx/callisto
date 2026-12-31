use super::terminal_safe;

#[test]
fn control_sequences_and_workflow_commands_are_defused() {
    for (raw, safe) in [
        ("plain\ttext\nnext", "plain\ttext\nnext"),
        ("\u{1b}[32mok\u{1b}[0m", "\u{1b}[32mok\u{1b}[0m"),
        ("a\u{1b}[2Jb\u{1b}]0;title\u{7}c\u{1b}]8;;u\u{1b}\\d\re\u{8}", "abcde"),
        ("::add-mask::x", ": :add-mask::x"),
        ("  ::error::x", "  : :error::x"),
        ("\r::stop-commands::t", ": :stop-commands::t"),
        ("see ##[error]x", "see ## [error]x"),
        ("std::io::Error", "std::io::Error"),
    ] {
        assert_eq!(terminal_safe(raw), safe, "{raw:?}");
    }
}
