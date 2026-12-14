//! Text files owned by a plugin. A scheme is private to one instance.
//! Keep provider context, immutable authority and opaque file key distinct.
//! Never use a display name as the identity of a replaceable resource.

pub use crate::bindings::wisp::workspace::types::{Resource, SaveRequest, VirtualFile};
use crate::{Error, Result, bindings::wisp::workspace::host, host::inside_wisp};

/// Maximum UTF-8 size of a document and of one save.
pub const MAX_BYTES: usize = 1 << 20;

/// Register during activation. The same scheme in another plugin is separate.
pub fn register(scheme: &str) -> Result<()> {
    inside_wisp("workspace.register-scheme");
    host::register_scheme(scheme).map_err(|e| Error::host("workspace.register-scheme", e))
}

impl VirtualFile {
    /// Present a snapshot. Reopening never replaces a dirty editor.
    pub fn open(&self) -> Result<()> {
        inside_wisp("workspace.open-virtual");
        host::open_virtual(self).map_err(|e| Error::host("workspace.open-virtual", e))
    }
}

impl Resource {
    /// Invalidate the open snapshot after a change, rename or deletion.
    pub fn changed(&self) -> Result<()> {
        inside_wisp("workspace.virtual-changed");
        host::virtual_changed(self).map_err(|e| Error::host("workspace.virtual-changed", e))
    }
}

impl SaveRequest {
    /// Call once, after comparing the original revision at the destination.
    /// On conflict or uncertain outcome return an error. The edits survive.
    pub fn finish(self, outcome: std::result::Result<String, String>) -> Result<()> {
        finish(self.id, outcome)
    }
}

pub(crate) fn finish(id: u64, outcome: std::result::Result<String, String>) -> Result<()> {
    inside_wisp("workspace.finish-save");
    host::finish_save(id, outcome.as_deref().map_err(String::as_str))
        .map_err(|e| Error::host("workspace.finish-save", e))
}

/// Metadata for a directory entry. Only regular UTF-8 files can be opened.
#[derive(Clone, Debug)]
pub struct Entry {
    pub location: Resource,
    pub title: String,
    pub directory: bool,
    pub bytes: u64,
    pub revision: String,
}

/// Provider operations used by a plugin's native browser. Revalidate identity
/// on every call. Reject stale revisions and existing rename destinations.
/// Return at most `limit` entries and never read more than `limit` bytes.
#[allow(async_fn_in_trait)]
pub trait Provider {
    async fn stat(&self, file: &Resource) -> Result<Entry>;
    async fn list(&self, directory: &Resource, limit: usize) -> Result<Vec<Entry>>;
    async fn read(&self, file: &Resource, limit: usize) -> Result<VirtualFile>;
}

/// Optional mutation support. Pass `save` from `Plugin::virtual_save` and
/// call `SaveRequest::finish` with the resulting revision. Notify open
/// editors through `Resource::changed` after a rename or deletion.
#[allow(async_fn_in_trait)]
pub trait Writable: Provider {
    async fn save(&self, request: &SaveRequest) -> Result<String>;
    async fn rename(&self, file: &Resource, revision: &str, name: &str) -> Result<Resource>;
    async fn delete(&self, file: &Resource, revision: &str) -> Result<()>;
}
