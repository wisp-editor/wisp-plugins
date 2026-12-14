//! The raw bindings to the `wisp:*` packages, generated from `wit/`. The
//! SDK's modules wrap them, and plugins don't need them, but the records
//! they define are the SDK's data types, re-exported from each module with
//! builder methods added there.

wit_bindgen::generate!({
    path: "wit",
    world: "wisp:plugin/plugin",
    generate_all,
    // The plugin's crate expands the export macro, and reaches the
    // bindings and wit-bindgen's runtime through this crate.
    pub_export_macro: true,
    export_macro_name: "__export_plugin",
    default_bindings_module: "wisp_sdk::bindings",
    runtime_path: "wisp_sdk::__private::wit_bindgen::rt",
    additional_derives: [PartialEq, Eq, Hash],
    // Its values are floats, so it compares and hashes by their bits below.
    additional_derives_ignore: ["sparkline","chart"],
});

impl PartialEq for wisp::view::types::Sparkline {
    /// Equal when every value has the same bits, so it agrees with `Hash`.
    fn eq(&self, other: &Self) -> bool {
        let bits = |values: &[f64]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        bits(&self.values) == bits(&other.values)
            && self.max.map(f64::to_bits) == other.max.map(f64::to_bits)
            && self.tone == other.tone
            && self.label == other.label
    }
}

impl Eq for wisp::view::types::Sparkline {}

impl std::hash::Hash for wisp::view::types::Sparkline {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for value in &self.values {
            value.to_bits().hash(state);
        }
        self.max.map(f64::to_bits).hash(state);
        self.tone.hash(state);
        self.label.hash(state);
    }
}

impl PartialEq for wisp::visual::host::Chart {
    fn eq(&self, other: &Self) -> bool {
        self.maximum.to_bits() == other.maximum.to_bits()
            && self.x_label == other.x_label
            && self.y_label == other.y_label
            && self.tone == other.tone
            && self
                .values
                .iter()
                .map(|v| v.to_bits())
                .eq(other.values.iter().map(|v| v.to_bits()))
    }
}
impl Eq for wisp::visual::host::Chart {}
impl std::hash::Hash for wisp::visual::host::Chart {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.x_label.hash(state);
        self.y_label.hash(state);
        self.maximum.to_bits().hash(state);
        self.tone.hash(state);
        for value in &self.values {
            value.to_bits().hash(state)
        }
    }
}
