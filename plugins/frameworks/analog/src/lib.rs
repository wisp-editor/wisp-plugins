use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "AnalogJS";
    const DEPENDENCIES: &'static [&'static str] = &["@analogjs/platform", "@analogjs/router"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Route", "src/app/pages/**/*.page.ts"),
        ("Server", "src/server/**/*.ts"),
        ("Server", "**/*.server.ts"),
        ("Template", "**/*.html"),
        ("Source", "src/**/*.ts"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/analog");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "src/app/pages/index.page.ts"),
            ("Server", "src/server/entry.ts"),
        ],
    );
}
