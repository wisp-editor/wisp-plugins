use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Qwik City";
    const DEPENDENCIES: &'static [&'static str] = &["@builder.io/qwik-city"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Route", "src/routes/**/index.{ts,js,tsx,jsx,md,mdx}"),
        ("Layout", "src/routes/**/layout*.{ts,js,tsx,jsx}"),
        ("Component", "src/**/*.{tsx,jsx}"),
        ("Source", "src/**/*.{ts,js}"),
    ];
    const SOURCE_MAP_DIRECTORY: Option<&'static str> = Some("src");
    fn section_query(file: &std::path::Path) -> Option<&'static str> {
        js_frameworks::qwik_sections(file)
    }
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/qwik-city");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "src/routes/index.tsx"),
            ("Component", "src/components/Badge.tsx"),
        ],
    );
}
