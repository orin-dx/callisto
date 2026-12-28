use super::*;

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_declared_workspace_owns_its_packages_with_no_lockfile_anywhere() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{"name":"marker","private":true}"#);
    write(
        dir.path(),
        "web/package.json",
        r#"{"name":"web","private":true,"workspaces":["packages/*"]}"#,
    );
    write(
        dir.path(),
        "web/packages/a/package.json",
        r#"{"name":"a","version":"1.0.0"}"#,
    );
    assert_eq!(
        npm_workspace_dir(dir.path(), Path::new("web/packages/a")).unwrap(),
        Path::new("web")
    );
}

/// A lockfile beside the package is a lockfile, not a workspace: the declaring directory above it still owns it.
#[test]
fn a_lockfile_beside_a_package_does_not_take_it_out_of_its_declared_workspace() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "web/package.json",
        r#"{"name":"web","private":true,"workspaces":["packages/*"]}"#,
    );
    write(
        dir.path(),
        "web/packages/a/package.json",
        r#"{"name":"a","version":"1.0.0"}"#,
    );
    write(dir.path(), "web/packages/a/package-lock.json", "{}");
    assert_eq!(
        npm_workspace_dir(dir.path(), Path::new("web/packages/a")).unwrap(),
        Path::new("web")
    );
}

#[test]
fn pnpm_workspace_yaml_declares_one_and_a_lockfile_decides_only_when_nothing_is_declared() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "apps/pnpm-workspace.yaml", "packages:\n  - 'x/*'\n");
    write(dir.path(), "apps/x/a/package.json", r#"{"name":"a","version":"1.0.0"}"#);
    write(dir.path(), "solo/yarn.lock", "");
    write(dir.path(), "solo/pkg/package.json", r#"{"name":"b","version":"1.0.0"}"#);
    write(dir.path(), "bare/pkg/package.json", r#"{"name":"c","version":"1.0.0"}"#);
    assert_eq!(
        npm_workspace_dir(dir.path(), Path::new("apps/x/a")).unwrap(),
        Path::new("apps")
    );
    assert_eq!(
        npm_workspace_dir(dir.path(), Path::new("solo/pkg")).unwrap(),
        Path::new("solo")
    );
    assert_eq!(
        npm_workspace_dir(dir.path(), Path::new("bare/pkg")).unwrap(),
        Path::new("")
    );
    assert_eq!(npm_workspace_dir(dir.path(), Path::new(".")).unwrap(), Path::new(""));
}

#[test]
fn a_declared_uv_workspace_owns_its_members() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "py/pyproject.toml",
        "[tool.uv.workspace]\nmembers = [\"libs/*\"]\n",
    );
    write(
        dir.path(),
        "py/libs/a/pyproject.toml",
        "[project]\nname = \"a\"\nversion = \"1.0.0\"\n",
    );
    assert_eq!(
        python_workspace_dir(dir.path(), Path::new("py/libs/a")).unwrap(),
        Path::new("py")
    );
}

#[test]
fn workspace_owner_cache_matches_uncached_resolution_across_siblings() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "web/package.json",
        r#"{"name":"web","private":true,"workspaces":["packages/*"]}"#,
    );
    write(
        dir.path(),
        "web/packages/a/package.json",
        r#"{"name":"a","version":"1.0.0"}"#,
    );
    write(
        dir.path(),
        "web/packages/b/package.json",
        r#"{"name":"b","version":"1.0.0"}"#,
    );
    write(
        dir.path(),
        "py/pyproject.toml",
        "[tool.uv.workspace]\nmembers = [\"libs/*\"]\n",
    );
    write(
        dir.path(),
        "py/libs/a/pyproject.toml",
        "[project]\nname = \"a\"\nversion = \"1.0.0\"\n",
    );
    write(
        dir.path(),
        "py/libs/b/pyproject.toml",
        "[project]\nname = \"b\"\nversion = \"1.0.0\"\n",
    );

    let mut cache = WorkspaceOwnerCache::default();
    assert_eq!(
        cache
            .npm_workspace_dir(dir.path(), Path::new("web/packages/a"))
            .unwrap(),
        Path::new("web")
    );
    assert_eq!(
        cache
            .npm_workspace_dir(dir.path(), Path::new("web/packages/b"))
            .unwrap(),
        Path::new("web")
    );
    assert_eq!(
        cache
            .npm_workspace_dir(dir.path(), Path::new("web/packages/a"))
            .unwrap(),
        Path::new("web")
    );
    assert_eq!(
        cache.python_workspace_dir(dir.path(), Path::new("py/libs/a")).unwrap(),
        Path::new("py")
    );
    assert_eq!(
        cache.python_workspace_dir(dir.path(), Path::new("py/libs/b")).unwrap(),
        Path::new("py")
    );
}
