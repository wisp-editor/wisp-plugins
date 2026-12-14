use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Vue Project";
    const DEPENDENCIES: &'static [&'static str] = &["vue"];
    const EXCLUDE: &'static [&'static str] = &["nuxt"];
    const FILES: &'static [(&'static str, &'static str)] =
        &[("Component", "**/*.vue"), ("Source", "**/*.{ts,js}")];
    fn section_query(file: &std::path::Path) -> Option<&'static str> {
        js_frameworks::vue_sections(file)
    }
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/js-ts/apps/vue");
    js_frameworks::check_fixture::<Project>(&root, &[("Component", "App.vue")]);
}
