use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "SolidJS";
    const DEPENDENCIES: &'static [&'static str] = &["solid-js"];
    const EXCLUDE: &'static [&'static str] = &["@solidjs/start"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Component", "src/**/*.{tsx,jsx}"),
        ("Source", "src/**/*.{ts,js}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/js-ts/apps/solid");
    js_frameworks::check_fixture::<Project>(&root, &[("Component", "src/main.tsx")]);
}
