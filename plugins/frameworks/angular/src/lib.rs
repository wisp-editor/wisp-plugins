use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Angular";
    const DEPENDENCIES: &'static [&'static str] = &["@angular/core"];
    const EXCLUDE: &'static [&'static str] = &["@analogjs/platform", "@analogjs/router"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Routes", "**/*routes.ts"),
        ("Template", "**/*.html"),
        ("Style", "**/*.{css,scss,less}"),
        ("Source", "**/*.ts"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/angular");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Template", "src/app.component.html"),
            ("Source", "src/main.ts"),
        ],
    );
}
