use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "TanStack Start";
    const DEPENDENCIES: &'static [&'static str] = &["@tanstack/react-start"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Router", "src/router.{ts,tsx,js,jsx}"),
        ("Route", "src/routes/**/*.{ts,js,tsx,jsx}"),
        ("Component", "**/*.{tsx,jsx}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/tanstack-start");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "src/routes/index.tsx"),
            ("Route", "src/routes/greeting.ts"),
        ],
    );
}
