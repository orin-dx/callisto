//! The one contract for interactive prompts: where they may run, how they end, and how `$EDITOR` is used.

use std::io::IsTerminal as _;

use inquire::validator::Validation;
use inquire::Text;

use crate::cli::OutputFormat;
use crate::error::CliError;
use crate::output::prompt_line;

/// Proof that this run may prompt; only [`Prompts::detect`] makes one.
pub struct Prompts(());

impl Prompts {
    /// Prompts need a person at the terminal (stdin, and stderr where they draw) and a text run: `--format json` is for
    /// scripts and never prompts.
    pub fn detect(format: OutputFormat) -> Option<Self> {
        (format == OutputFormat::Text && std::io::stdin().is_terminal() && std::io::stderr().is_terminal())
            .then_some(Self(()))
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self(())
    }
}

/// Printed whenever a prompt run ends without writing.
pub const CANCELLED: &str = "Cancelled, nothing written.";

/// Exit status for a prompt cancelled with Esc or Ctrl-C: 130, as shells report SIGINT.
pub const CANCELLED_EXIT: u8 = 130;

/// A package in a list: the name the list shows, and its `ecosystem/name` id, which is also accepted when typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub name: String,
    pub id: String,
}

impl Listed {
    /// An entry shown by its id.
    pub fn by_id(id: &str) -> Self {
        Self {
            name: id.to_owned(),
            id: id.to_owned(),
        }
    }
}

/// Asks which of `items` to pick, as `git add -i` does: the list is printed once, numbered, with `marked` ones starred,
/// then one typed line answers. Nothing is redrawn, so no terminal size or resize can misdraw it. Enter keeps the marked
/// ones (and, when `empty_ok`, picks none if none is marked); an answer that names nothing listed is asked again with
/// the reason.
pub(crate) fn pick_many(
    heading: &str,
    items: &[Listed],
    marked: &[bool],
    empty_ok: bool,
) -> Result<Vec<usize>, CliError> {
    let by_name = |word: &str| listed_name(items, word);
    let words = Words::for_list(items, &by_name);
    print_list(heading, items, marked)?;
    let (lead, what) = (words.lead(), words.what());
    if marked.contains(&true) {
        prompt_line(&format!("{lead}Enter keeps the * ones, or type {what}. Esc cancels."))?;
    } else if empty_ok {
        prompt_line(&format!("{lead}Enter picks none, or type {what}. Esc cancels."))?;
    } else {
        prompt_line(&format!("{lead}Type {what}. Esc cancels."))?;
    }
    read_answer(items, marked, false, words)
}

/// How a typed word picks from a list: by name, else by row; or only by row when some listed name or id cannot be
/// typed back exactly, so no typed text is split into, or taken for, another entry.
#[derive(Clone, Copy)]
enum Words<'a> {
    NamesOrRows(NameLookup<'a>),
    RowsOnly,
}

impl<'a> Words<'a> {
    fn for_list(items: &[Listed], by_name: NameLookup<'a>) -> Self {
        if items.iter().all(|item| typable(&item.name) && typable(&item.id)) {
            Self::NamesOrRows(by_name)
        } else {
            Self::RowsOnly
        }
    }

    /// Said before a rows-only list's hint.
    fn lead(self) -> &'static str {
        match self {
            Self::NamesOrRows(_) => "",
            Self::RowsOnly => "Some names here cannot be typed, so pick by row number. ",
        }
    }

    /// What may be typed to pick several.
    fn what(self) -> &'static str {
        match self {
            Self::NamesOrRows(_) => "numbers, ranges or names",
            Self::RowsOnly => "numbers or ranges",
        }
    }
}

/// Whether `text`, typed as a list shows it, is one word equal to it.
fn typable(text: &str) -> bool {
    !text.is_empty() && !text.contains(separator) && text.escape_debug().eq(text.chars())
}

/// Words in an answer are separated by spaces or commas.
fn separator(c: char) -> bool {
    c == ',' || c.is_whitespace()
}

/// Which listed entry a typed word names: `None` when it names nothing, so it may be a row number, and `Err` with the
/// reason when what it names cannot be picked.
pub(crate) type NameLookup<'a> = &'a dyn Fn(&str) -> Option<Result<usize, String>>;

/// A word names the entry it is the listed name or `ecosystem/name` id of.
fn listed_name(items: &[Listed], word: &str) -> Option<Result<usize, String>> {
    items
        .iter()
        .position(|item| item.name == word || item.id == word)
        .map(Ok)
}

/// Asks for exactly one of `ids`, the way [`pick_many`] asks for several, with typed names resolved by `by_name`.
pub(crate) fn pick_one(heading: &str, ids: &[String], by_name: NameLookup<'_>) -> Result<usize, CliError> {
    let items: Vec<Listed> = ids.iter().map(|id| Listed::by_id(id)).collect();
    let words = Words::for_list(&items, by_name);
    print_list(heading, &items, &[])?;
    match words {
        Words::NamesOrRows(_) => prompt_line("Type a number or a name. Esc cancels.")?,
        Words::RowsOnly => prompt_line(&format!("{}Type a number. Esc cancels.", words.lead()))?,
    }
    let picked = read_answer(&items, &[], true, words)?;
    Ok(*picked
        .first()
        .expect("the validator accepts only an answer naming exactly one entry"))
}

fn print_list(heading: &str, items: &[Listed], marked: &[bool]) -> std::io::Result<()> {
    let width = items.len().to_string().len();
    let mut text = format!("{heading}\n");
    for (index, item) in items.iter().enumerate() {
        let mark = if marked.get(index) == Some(&true) { '*' } else { ' ' };
        // A control character in a manifest's name must not drive the terminal.
        text.push_str(&format!(
            "  {:>width$} {mark} {}\n",
            index + 1,
            item.name.escape_debug()
        ));
    }
    std::io::Write::write_all(&mut std::io::stderr(), text.as_bytes())
}

/// One line typed at a single-line prompt; the prompt's validator asks again with the reason until [`answer`] accepts
/// it, and Esc or Ctrl-C is [`CliError::Cancelled`].
fn read_answer(items: &[Listed], marked: &[bool], one: bool, words: Words<'_>) -> Result<Vec<usize>, CliError> {
    let (valid_items, valid_marked) = (items.to_vec(), marked.to_vec());
    let line = Text::new("Your answer")
        .with_validator(move |line: &str| {
            Ok(match answer(line, &valid_items, &valid_marked, one, words) {
                Ok(_) => Validation::Valid,
                Err(reason) => Validation::Invalid(reason.into()),
            })
        })
        .prompt()?;
    Ok(answer(&line, items, marked, one, words).expect("the validator accepted this line"))
}

/// The listed indices a typed line picks: the `marked` ones for an empty line (when several may be picked), else the
/// ones [`choices`] names; `one` requires exactly one.
fn answer(line: &str, items: &[Listed], marked: &[bool], one: bool, words: Words<'_>) -> Result<Vec<usize>, String> {
    let picked = match (line.trim().is_empty(), one) {
        (true, false) => (0..items.len())
            .filter(|&index| marked.get(index) == Some(&true))
            .collect(),
        (true, true) => Vec::new(),
        (false, _) => choices(line, items.len(), words)?,
    };
    if one && picked.len() != 1 {
        return Err("pick exactly one".to_owned());
    }
    Ok(picked)
}

/// The indices of a `len`-entry list an answer names, in list order. A word is a name the lookup resolves, else a number
/// or range counted from 1 (`3`, `1-3`); in a rows-only list it is only a number or range. Words are separated by
/// spaces or commas, and an answer must name at least one.
fn choices(answer: &str, len: usize, words: Words<'_>) -> Result<Vec<usize>, String> {
    let mut picked = std::collections::BTreeSet::new();
    let mut count = 0;
    for word in answer.split(separator).filter(|word| !word.is_empty()) {
        count += 1;
        let shown = word.escape_debug();
        let indices = match words {
            // An exact name wins over a row number; the review before writing shows what was picked.
            Words::NamesOrRows(by_name) => match (by_name(word), numbered(word, len)) {
                (Some(named), _) => named.map(|index| index..=index)?,
                (None, Some(range)) => range?,
                (None, None) => return Err(format!("`{shown}` is not a number, a range or a listed name")),
            },
            Words::RowsOnly => numbered(word, len).unwrap_or_else(|| {
                Err(format!(
                    "`{shown}` is not a row number; some names here cannot be typed"
                ))
            })?,
        };
        picked.extend(indices);
    }
    if count == 0 {
        return Err(match words {
            Words::NamesOrRows(_) => "type at least one number, range or name",
            Words::RowsOnly => "type at least one number or range",
        }
        .to_owned());
    }
    Ok(picked.into_iter().collect())
}

/// `n` or `a-b`, counted from 1, as indices; `None` when the word is shaped like neither, `Some(Err)` when the rows are
/// not in the list.
fn numbered(word: &str, len: usize) -> Option<Result<std::ops::RangeInclusive<usize>, String>> {
    let (first, last) = word.split_once('-').unwrap_or((word, word));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(first) || !digits(last) {
        return None;
    }
    let listed = |text: &str| text.parse::<usize>().ok().filter(|number| (1..=len).contains(number));
    Some(match (listed(first), listed(last)) {
        (Some(low), Some(high)) if low <= high => Ok(low - 1..=high - 1),
        (Some(_), Some(_)) => Err(format!("`{word}` runs backwards; put the lower number first")),
        _ => Err(format!("`{word}` is not in the list (1-{len})")),
    })
}

/// The editor named by `$VISUAL`, else `$EDITOR`.
pub struct Editor {
    variable: &'static str,
    command: String,
}

/// Why the editor could not be used; its message is the warning to print.
#[derive(Debug, thiserror::Error)]
#[error("cannot use ${variable} (`{command}`): {reason}; asking for the summary here instead")]
pub struct EditorUnusable {
    variable: &'static str,
    command: String,
    reason: String,
}

impl Editor {
    /// An empty or blank setting is unset.
    pub fn from_env() -> Option<Self> {
        ["VISUAL", "EDITOR"].into_iter().find_map(|variable| {
            let command = std::env::var(variable).ok()?;
            (!command.trim().is_empty()).then_some(Self { variable, command })
        })
    }

    /// `VISUAL` or `EDITOR`, whichever named it.
    pub fn variable(&self) -> &'static str {
        self.variable
    }

    /// Opens the editor on an empty file and returns what was saved. `None` when the editor exits non-zero (an abort,
    /// as `:cq` in Vim). The editor draws on stderr so stdout stays for the report.
    pub fn edit(self) -> Result<Option<String>, EditorUnusable> {
        self.try_edit().map_err(|reason| EditorUnusable {
            variable: self.variable,
            command: self.command,
            reason,
        })
    }

    fn try_edit(&self) -> Result<Option<String>, String> {
        let words = editor_words(&self.command, cfg!(windows))?;
        let Some((program, args)) = words.split_first() else {
            return Err("it names no program".to_owned());
        };
        let failed = |error: std::io::Error| error.to_string();
        let file = tempfile::Builder::new()
            .prefix("callisto-")
            .suffix(".txt")
            .tempfile()
            .map_err(failed)?;
        let _editor_owns_ctrl_c = editor_owns_ctrl_c::enter().map_err(failed)?;
        let status = callisto_model::CredentialPolicy::child_command(program, &[], &[])
            .args(args)
            .arg(file.path())
            .stdout(std::io::stderr())
            .status()
            .map_err(|error| format!("`{program}` did not start: {error}"))?;
        if !status.success() {
            return Ok(None);
        }
        let saved = std::fs::read(file.path()).map_err(failed)?;
        String::from_utf8(saved)
            .map(Some)
            .map_err(|error| format!("what it saved is not UTF-8 text: {}", error.utf8_error()))
    }
}

/// The program and arguments an editor setting names. Unix settings follow shell quoting; Windows paths use
/// backslashes as separators, so there a setting splits on whitespace outside single or double quotes (as Git for
/// Windows' sh does) and keeps every backslash.
fn editor_words(command: &str, windows: bool) -> Result<Vec<String>, String> {
    if !windows {
        return shell_words::split(command).map_err(|error| format!("it does not split into words: {error}"));
    }
    let mut words = Vec::new();
    let (mut word, mut quote, mut started) = (String::new(), None::<char>, false);
    for c in command.chars() {
        match c {
            '"' | '\'' if quote.is_none() => (quote, started) = (Some(c), true),
            c if quote == Some(c) => quote = None,
            c if c.is_whitespace() && quote.is_none() => {
                if started {
                    words.push(std::mem::take(&mut word));
                }
                started = false;
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("it does not split into words: a quote is not closed".to_owned());
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

#[cfg(unix)]
mod editor_owns_ctrl_c {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use signal_hook::consts::SIGINT;

    /// Ctrl-C in a line-mode editor reaches this process too: as Git's `launch_editor` does, ignore SIGINT while the
    /// editor runs and let its exit status decide. Dropping this gives SIGINT its default action back.
    pub struct Guard(Arc<AtomicBool>);

    pub fn enter() -> std::io::Result<Guard> {
        let default_action = Arc::new(AtomicBool::new(false));
        signal_hook::flag::register_conditional_default(SIGINT, Arc::clone(&default_action))?;
        Ok(Guard(default_action))
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(not(unix))]
mod editor_owns_ctrl_c {
    pub struct Guard;

    pub fn enter() -> std::io::Result<Guard> {
        Ok(Guard)
    }
}

#[cfg(test)]
mod tests;
