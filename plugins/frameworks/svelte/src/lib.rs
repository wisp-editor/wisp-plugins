use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Svelte";
    const DEPENDENCIES: &'static [&'static str] = &["svelte"];
    const EXCLUDE: &'static [&'static str] = &["@sveltejs/kit"];
    const FILES: &'static [(&'static str, &'static str)] =
        &[("Component", "**/*.svelte"), ("Source", "src/**/*.{ts,js}")];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/svelte");
    js_frameworks::check_fixture::<Project>(&root, &[("Component", "src/App.svelte")]);
}
