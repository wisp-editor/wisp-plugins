use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "React";
    const DEPENDENCIES: &'static [&'static str] = &["react"];
    const EXCLUDE: &'static [&'static str] =
        &["next", "@react-router/dev", "@tanstack/react-start"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Component", "**/*.{tsx,jsx}"),
        ("Source", "src/**/*.{ts,js}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/js-ts/apps/react");
    js_frameworks::check_fixture::<Project>(&root, &[("Component", "src/main.tsx")]);
}
