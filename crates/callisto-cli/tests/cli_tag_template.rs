//! Changing a package's `tag-template` must not silently orphan the tags the
//! previous template produced.

use std::fs;

use callisto_fixtures::git::run_git as git;

#[test]
fn red_c3_renamed_tag_template_still_finds_prior_tags() {
    let value = status_with_tag(
        "tag-template = \"bar@{version}\"\nprevious-tag-templates = [\"foo@{version}\"]",
        "foo@1.0.0",
    );
    let text = value.to_string();
    let last_released = find_key(&value, "lastReleasedVersion");
    let diagnosed = text.contains("tag-template") || text.contains("tagTemplate");
    assert!(
        last_released.as_deref() == Some("1.0.0") || diagnosed,
        "lastReleasedVersion is {last_released:?} and no diagnostic reports the orphaned tags; status: {text}"
    );
}

/// A template's literal text is part of the tag name, not a glob.
#[test]
fn literal_braces_in_tag_templates_find_their_tags() {
    for (rule, tag) in [
        ("tag-template = \"foo{a,b}@{version}\"", "foo{a,b}@1.0.0"),
        ("tag-template = \"v{version}{rc}\"", "v1.0.0{rc}"),
        ("tag-template = \"foo]x@{version}\"", "foo]x@1.0.0"),
        (
            "tag-template = \"bar@{version}\"\nprevious-tag-templates = [\"foo{a,b}@{version}\"]",
            "foo{a,b}@1.0.0",
        ),
    ] {
        let value = status_with_tag(rule, tag);
        assert_eq!(
            find_key(&value, "lastReleasedVersion").as_deref(),
            Some("1.0.0"),
            "{rule}: {value}"
        );
    }
}

/// `status` of a one-crate workspace whose `cargo/foo` rule is `rule`, tagged `tag`.
fn status_with_tag(rule: &str, tag: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/foo\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("crates/foo/src")).unwrap();
    fs::write(
        root.join("crates/foo/Cargo.toml"),
        "[package]\nname = \"foo\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(root.join("crates/foo/src/lib.rs"), "\n").unwrap();
    fs::write(
        root.join("callisto.toml"),
        format!("[[package]]\nmatch = \"cargo/foo\"\n{rule}\n"),
    )
    .unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "initial"]);
    git(root, &["tag", tag]);

    let status = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--format", "json", "--cwd", root.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "status failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    serde_json::from_slice(&status.stdout).unwrap()
}

fn find_key(value: &serde_json::Value, key: &str) -> Option<String> {
    match value {
        serde_json::Value::Object(map) => map
            .get(key)
            .and_then(|found| found.as_str().map(str::to_owned))
            .or_else(|| map.values().find_map(|inner| find_key(inner, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|item| find_key(item, key)),
        _ => None,
    }
}
