use js_frameworks::{Definition, Framework};

struct Project;
impl Definition for Project {
    const NAME: &'static str = "Nuxt";
    const DEPENDENCIES: &'static [&'static str] = &["nuxt"];
    const FILES: &'static [(&'static str, &'static str)] = &[
        ("Route", "{app/pages,pages}/**/*.vue"),
        ("Server", "server/**/*.{ts,js}"),
        ("Composable", "{app/composables,composables}/**/*.{ts,js}"),
        ("Component", "**/*.vue"),
    ];
    fn client_mount(package: &std::path::Path) -> Option<(&'static str, std::path::PathBuf)> {
        let app = package.join("app");
        let root = if app.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            app
        } else {
            package.to_owned()
        };
        Some(("/_nuxt", root))
    }
    fn section_query(file: &std::path::Path) -> Option<&'static str> {
        js_frameworks::vue_sections(file)
    }
}

wisp_sdk::export!(Framework<Project>);

#[test]
fn project_files_and_scripts() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/js-ts/apps/nuxt");
    assert_eq!(
        Project::client_mount(&root),
        Some(("/_nuxt", root.join("app")))
    );
    js_frameworks::check_fixture::<Project>(
        &root,
        &[
            ("Route", "app/pages/index.vue"),
            ("Composable", "app/composables/useGreeting.ts"),
            ("Server", "server/api/greeting.get.ts"),
        ],
    );
}
