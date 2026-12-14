use super::*;

fn sample() -> Project {
    serde_json::from_str(r#"{"package":"apps/web","runtime":"bun","manager":"pnpm"}"#).unwrap()
}

#[test]
fn scripts_use_argv_and_the_owning_directory() {
    let root = Path::new("/repo");
    let project = sample();
    let (cwd, file) = paths(root, Path::new("apps/web/test.ts"), &project).unwrap();
    let items = choices(
        &project,
        ["start:dev", "-C", "\nrun", ""]
            .into_iter()
            .map(|s| (s.to_owned(), "never pasted".to_owned()))
            .collect(),
    );
    assert_eq!(items[0], Choice::File("bun"));
    assert_eq!(items.len(), 7);
    let (ty, config) = items[3].configuration(&cwd, &file, "").unwrap();
    assert_eq!(ty, "pwa-node");
    assert_eq!(config["cwd"], json!(root.join("apps/web")));
    assert_eq!(config["runtimeArgs"], json!(["run", "start:dev"]));
    assert_eq!(config["runtimeExecutable"], "pnpm");
    assert_eq!(config["autoAttachChildProcesses"], true);
    assert_eq!(
        items[0].configuration(&cwd, &file, "").unwrap().1["program"],
        json!(root.join("apps/web/test.ts"))
    );
}

#[test]
fn package_cannot_redirect_to_a_sibling_or_parent() {
    let root = Path::new("/repo");
    for input in [
        "../test.ts",
        "apps/web/../test.ts",
        "apps/web2/test.ts",
        "/different/test.ts",
    ] {
        assert!(paths(root, Path::new(input), &sample()).is_err());
    }
    let mut project = sample();
    project.package = "../repo".into();
    assert!(paths(root, Path::new("apps/web/test.ts"), &project).is_err());
}

#[test]
fn attach_accepts_only_local_addresses_and_sets_no_program() {
    let path = Path::new("/repo");
    for (rt, valid) in [
        ("node", "9229"),
        ("deno", "ws://127.0.0.1:5112/uuid-1"),
        ("bun", "ws://localhost:8080/q_7"),
    ] {
        let attach = Choice::Attach(rt);
        let (_, config) = attach.configuration(path, path, valid).unwrap();
        assert_eq!(config["request"], "attach");
        assert!(config.get("program").is_none());
        for bad in [
            "0",
            "65536",
            "ws://localhost:0/id",
            "ws://127.0.0.1:8@other/id",
            "ws://example.com:7/id",
        ] {
            assert!(attach.configuration(path, path, bad).is_err());
        }
    }
}
