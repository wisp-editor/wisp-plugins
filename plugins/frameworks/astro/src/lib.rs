use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Astro";
    const DEPENDENCIES: &'static [&'static str] = &["astro"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Page", "src/pages/**/*.astro"),
        ("Endpoint", "src/pages/**/*.{js,ts}"),
        ("Layout", "src/layouts/**/*.astro"),
        ("Component", "src/**/*.{astro,tsx,jsx,svelte,vue}"),
        ("Source", "src/**/*.{js,ts}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/js-ts/apps/astro");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Page", "src/pages/index.astro"),
            ("Endpoint", "src/pages/greeting.ts"),
            ("Component", "src/components/Badge.astro"),
        ],
    );
}
