use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Next.js";
    const DEPENDENCIES: &'static [&'static str] = &["next"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Route", "{app,src/app}/**/page.{js,ts,jsx,tsx}"),
        ("Handler", "{app,src/app}/**/route.{js,ts}"),
        ("Layout", "{app,src/app}/**/layout.{js,ts,jsx,tsx}"),
        ("Route", "{pages,src/pages}/**/*.{js,ts,jsx,tsx}"),
        ("Component", "**/*.{tsx,jsx}"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/js-ts/apps/next");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "app/page.tsx"),
            ("Handler", "app/greeting/route.ts"),
        ],
    );
}
