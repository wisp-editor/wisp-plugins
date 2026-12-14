use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "SolidStart";
    const DEPENDENCIES: &'static [&'static str] = &["@solidjs/start"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Route", "src/routes/**/*.{tsx,jsx}"),
        ("Endpoint", "src/routes/**/*.{js,ts}"),
        ("Component", "src/**/*.{tsx,jsx}"),
        ("Source", "src/**/*.{ts,js}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/solidstart");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "src/routes/index.tsx"),
            ("Endpoint", "src/routes/greeting.ts"),
        ],
    );
}
