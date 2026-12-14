use super::*;
use std::fs;

struct Example;
impl Definition for Example {
    const NAME: &'static str = "Example";
    const DEPENDENCIES: &'static [&'static str] = &["framework"];
    const EXCLUDE: &'static [&'static str] = &["meta-framework"];
    const FILES: &'static [(&'static str, &'static str)] =
        &[("Route", "src/routes/**/*.ts"), ("Source", "**/*.ts")];
}

#[test]
fn package_and_manager_must_match_before_running_a_script() {
    let tmp = tempfile::tempdir().unwrap();
    let manifest = tmp.path().join("package.json");
    let load = |manager: &str| Package::load::<Example>(tmp.path().to_owned(), manager.into());
    for data in [
        r#"{}"#,
        r#"{"dependencies":{"unrelated":"framework"}}"#,
        r#"{"devDependencies":{"framework":"1","meta-framework":"1"}}"#,
    ] {
        fs::write(&manifest, data).unwrap();
        assert!(load("npm").is_err());
    }
    fs::write(&manifest,r#"{"dependencies":{"framework":"1"},"scripts":{"start":"vite","test":"vitest","dev":"  "}}"#).unwrap();
    assert!(load("tools/npm").is_err());
    let project = load("pnpm").unwrap();
    assert_eq!(project.script("dev").unwrap(), "start");
    assert_eq!(project.script("test").unwrap(), "test");
    assert!(project.script("build").is_err());
    assert!(project.script("--version").is_err());
}
#[test]
fn navigation_deduplicates_and_skips_nested_packages_and_generated_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in [
        "src/routes/index.ts",
        "app/package.json",
        "app/nested.ts",
        "src/example.spec.ts",
        "node_modules/dep/index.ts",
        "dist/index.ts",
        "src/__tests__/test.ts",
    ] {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("app"), root.join("alias")).unwrap();
    let entries = navigation::files::<Example>(root, false).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0], ("Route", root.join("src/routes/index.ts")));
    assert_eq!(navigation::files::<Example>(root, true).unwrap().len(), 2);
}
