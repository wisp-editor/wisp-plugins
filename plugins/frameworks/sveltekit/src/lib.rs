use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "SvelteKit";
    const DEPENDENCIES: &'static [&'static str] = &["@sveltejs/kit"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Page", "src/routes/**/+page.svelte"),
        ("Server load", "src/routes/**/+{page,layout}.server.{ts,js}"),
        ("Endpoint", "src/routes/**/+server.{ts,js}"),
        ("Layout", "src/routes/**/+layout.svelte"),
        ("Component", "**/*.svelte"),
    ];
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/js-ts/apps/sveltekit");
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Page", "src/routes/+page.svelte"),
            ("Server load", "src/routes/+page.server.ts"),
        ],
    );
}
