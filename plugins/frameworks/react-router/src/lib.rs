use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "React Router";
    const DEPENDENCIES: &'static [&'static str] =
        &["@react-router/dev", "react-router", "react-router-dom"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Routes", "app/routes.{ts,js}"),
        ("Route", "app/routes/**/*.{ts,js,jsx,tsx}"),
        ("Route", "src/routes/**/*.{ts,js,jsx,tsx}"),
        ("Component", "**/*.{tsx,jsx}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/react-router");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "app/routes/home.tsx"),
            ("Route", "app/routes/greeting.ts"),
            ("Routes", "app/routes.ts"),
        ],
    );
}
