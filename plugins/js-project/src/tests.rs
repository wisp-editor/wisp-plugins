use super::project::{Query, resolve};
use std::{fs, path::Path};

fn query(file: &str) -> Query {
    Query {
        file: file.into(),
        ..Default::default()
    }
}

fn put(root: &Path, name: &str, contents: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn fresh_resolution_tracks_package_versions_and_workspace_boundaries() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "yarn.lock", "");
    put(root, "inner/pnpm-workspace.yaml", "packages: ['apps/*']");
    put(root, "inner/pnpm-lock.yaml", "");
    put(root, "node_modules/.bin/outer", "unrelated");
    for (name, version) in [("a", "1"), ("b", "2")] {
        let package = format!("inner/apps/{name}");
        let file = format!("{package}/index.ts");
        put(root, &file, "");
        put(root, &format!("{package}/package.json"), "{}");
        put(root, &format!("{package}/node_modules/.bin/tool"), version);
        let result = resolve(
            root,
            Query {
                tool: Some("tool".into()),
                ..query(&file)
            },
        )
        .unwrap();
        assert_eq!(result.package, Path::new(&package));
        assert_eq!(result.workspace, Path::new("inner"));
        assert_eq!(result.manager.as_deref(), Some("pnpm"));
        assert_eq!(
            fs::read_to_string(root.join(result.executable.unwrap())).unwrap(),
            version
        );
        assert!(
            resolve(
                root,
                Query {
                    tool: Some("outer".into()),
                    ..query(&file)
                }
            )
            .is_err()
        );
    }
    let lookup = || resolve(root, query("inner/apps/a/index.ts"));
    put(root, "inner/apps/a/tsconfig.json", "{}");
    assert!(
        lookup()
            .unwrap()
            .configs
            .contains(&"inner/apps/a/tsconfig.json".into())
    );
    fs::remove_file(root.join("inner/apps/a/tsconfig.json")).unwrap();
    assert!(
        !lookup()
            .unwrap()
            .configs
            .contains(&"inner/apps/a/tsconfig.json".into())
    );
    put(
        root,
        "inner/apps/a/package.json",
        r#"{"packageManager":"bun@1.3.3"}"#,
    );
    assert!(lookup().unwrap_err().contains("Conflicting"));
    put(root, "inner/apps/a/package-lock.json", "{}");
    assert!(lookup().is_err());
    put(root, "inner/apps/a/bun.lock", "");
    let explicit = resolve(
        root,
        Query {
            manager: Some("bun".into()),
            runtime: Some("node".into()),
            ..query("inner/apps/a/index.ts")
        },
    )
    .unwrap();
    assert_eq!(explicit.runtime, "node");
    assert_eq!(
        explicit.lockfile.unwrap(),
        Path::new("inner/apps/a/bun.lock")
    );
}

#[test]
fn markers_overrides_and_missing_tools() {
    for (marker, manager) in [
        ("bun.lockb", "bun"),
        ("yarn.lock", "yarn"),
        ("package-lock.json", "npm"),
        ("npm-shrinkwrap.json", "npm"),
        ("deno.jsonc", "deno"),
        ("pnpm-lock.yaml", "pnpm"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        put(root, marker, "{}");
        put(root, "package.json", "{}");
        put(root, "src/app.ts", "");
        let info = resolve(root, query("src/app.ts")).unwrap();
        assert_eq!(info.manager.as_deref(), Some(manager));
        assert_eq!(info.workspace, Path::new("."));
        let overridden = || {
            resolve(
                root,
                Query {
                    tool: Some("tool".into()),
                    executable: Some("bin/tool".into()),
                    ..query("src/app.ts")
                },
            )
        };
        assert!(overridden().is_err());
        put(root, "bin/tool", "");
        assert_eq!(
            overridden().unwrap().executable.unwrap(),
            Path::new("bin/tool")
        );
        for tool in ["", ".", "../escape", "/bin/sh", "a\\b", "c:foo"] {
            assert!(
                resolve(
                    root,
                    Query {
                        tool: Some(tool.into()),
                        ..query("src/app.ts")
                    }
                )
                .is_err()
            );
        }
        assert!(resolve(root, query("../a.ts")).is_err());
        assert!(resolve(root, query("/etc/passwd")).is_err());
    }
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_import_another_windows_files() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let other = tempfile::tempdir().unwrap();
    put(root, "package.json", "{}");
    put(root, "file.ts", "");
    put(other.path(), "tool", "");
    symlink(other.path(), root.join("outside")).unwrap();
    assert!(resolve(root, query("outside/tool")).is_err());
    fs::create_dir_all(root.join("node_modules/.bin")).unwrap();
    symlink(
        other.path().join("tool"),
        root.join("node_modules/.bin/tool"),
    )
    .unwrap();
    let lookup = || {
        resolve(
            root,
            Query {
                tool: Some("tool".into()),
                ..query("file.ts")
            },
        )
    };
    assert!(lookup().is_err());
    fs::remove_file(root.join("node_modules/.bin/tool")).unwrap();
    put(root, "node_modules/tool/cli", "ok");
    symlink("../tool/cli", root.join("node_modules/.bin/tool")).unwrap();
    assert!(lookup().is_ok());
}

#[test]
fn no_implicit_hoisting_from_an_unrelated_parent() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(root, "package.json", "{}");
    put(root, "node_modules/.bin/example", "");
    put(root, "child/package.json", "{}");
    put(root, "child/src/file.ts", "");
    let lookup = || {
        resolve(
            root,
            Query {
                tool: Some("example".into()),
                ..query("child/src/file.ts")
            },
        )
    };
    assert!(lookup().is_err());
    put(root, "package.json", r#"{"workspaces":["child"]}"#);
    assert!(lookup().is_ok());
}

#[test]
#[ignore = "pnpm install in fixtures/js-ts"]
fn mixed_workspace_tools() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/js-ts")
        .canonicalize()
        .unwrap();
    for (file, expected) in [
        ("apps/api/server.ts", "3.9.6"),
        ("apps/angular/src/main.ts", "3.8.2"),
    ] {
        let info = resolve(
            &root,
            Query {
                tool: Some("prettier".into()),
                ..query(file)
            },
        )
        .unwrap();
        assert_eq!(info.manager.as_deref(), Some("pnpm"));
        assert_eq!(info.workspace, Path::new("."));
        let output = std::process::Command::new(root.join(info.executable.unwrap()))
            .current_dir(root.join(info.package))
            .arg("--version")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), expected);
    }
}

#[test]
fn member_pin_keeps_workspace_and_explicit_manager_selects_membership() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "apps/web/package.json",
        r#"{"packageManager":"pnpm@10.32.1"}"#,
    );
    put(root, "apps/web/src/file.ts", "");
    put(root, "apps/web/src/yarn.lock", "");
    put(root, "apps/web/jest.config.cjs", "");
    put(
        root,
        "package.json",
        r#"{"packageManager":"pnpm@10.32.1","workspaces":["apps/*"]}"#,
    );
    put(root, "pnpm-workspace.yaml", "packages: ['apps/*']");
    put(root, "pnpm-lock.yaml", "");
    put(root, "node_modules/.bin/example", "");
    let lookup = |manager| {
        resolve(
            root,
            Query {
                manager,
                tool: Some("example".into()),
                ..query("apps/web/src/file.ts")
            },
        )
    };
    let info = lookup(None).unwrap();
    assert_eq!(info.lockfile.unwrap(), Path::new("pnpm-lock.yaml"));
    assert!(info.configs.contains(&"apps/web/jest.config.cjs".into()));
    put(root, "pnpm-workspace.yaml", "packages: ['libs/*']");
    put(root, "package-lock.json", "");
    assert!(lookup(None).is_err());
    let info = lookup(Some("npm".into())).unwrap();
    assert_eq!(info.lockfile.unwrap(), Path::new("package-lock.json"));
    assert_eq!(
        info.executable.unwrap(),
        Path::new("node_modules/.bin/example")
    );
}

#[cfg(unix)]
#[test]
fn excluded_parent_config_has_no_effect() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "package.json",
        r#"{"workspaces":["apps/*","!apps/web"]}"#,
    );
    put(root, "apps/web/package.json", "{}");
    put(root, "apps/web/index.ts", "");
    std::os::unix::fs::symlink("unrelated", root.join(".prettierrc")).unwrap();
    let info = resolve(root, query("apps/web/index.ts")).unwrap();
    assert_eq!(info.workspace, Path::new("apps/web"));
    assert!(info.configs.is_empty());
}
