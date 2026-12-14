//! The picker owns browsing and destructive actions. The editor owns drafts.
//! Only immutable IDs and pinned local Docker endpoints reach exec.
use super::{Settings, docker::ContextEntry, images};
use serde::de::DeserializeOwned;
use wisp_sdk::{
    Result,
    process::{Command, Pipe, Signal},
    settings,
    ui::{self, ConfirmOptions, InputOptions, PickItem, PickOptions},
    virtual_fs::{Entry, Provider, Resource, SaveRequest, VirtualFile, Writable},
    workspace::{self, Trust},
};

const HELPER: &str = include_str!("file_provider.py");
const LIMIT: usize = 65536;
const FAILED: &str = "Docker file operation failed. Check the container, Python 3, directory size, file type and permissions.";
const CONFLICT: &str = "The file changed. Reopen it and reconcile your edits.";

struct Files {
    trust: Trust,
}

async fn run(trust: Trust, command: Command, body: Option<Vec<u8>>) -> Result<String> {
    let process = trust.spawn(command.stdin(body.is_some()))?;
    if let Some(body) = body
        && let Err(error) = process
            .write_stdin(body)
            .and_then(|()| process.close_stdin())
    {
        let _ = process.kill(Signal::Kill);
        return Err(error);
    }
    let timeout = wisp_sdk::runtime::sleep(std::time::Duration::from_secs(10));
    let mut timeout = std::pin::pin!(timeout);
    let mut collect = std::pin::pin!(async {
        let mut output = process.output();
        let mut bytes = Vec::new();
        while let Some(chunk) = output.next().await {
            if chunk.pipe == Pipe::Stdout {
                if bytes.len() + chunk.bytes.len() > 1 << 20 {
                    process.kill(Signal::Kill)?;
                    return Err("Docker response exceeds 1 MiB.".into());
                }
                bytes.extend(chunk.bytes);
            }
        }
        if !process.wait().await.success() || !trust.is_current() {
            return Err(FAILED.into());
        }
        String::from_utf8(bytes).map_err(|_| FAILED.into())
    });
    std::future::poll_fn(|cx| {
        if timeout.as_mut().poll(cx).is_ready() {
            let _ = process.kill(Signal::Kill);
            return std::task::Poll::Ready(Err(
                "Docker timed out. Verify the file before retrying.".into(),
            ));
        }
        collect.as_mut().poll(cx)
    })
    .await
}

fn context(target: &ContextEntry) -> Result<String> {
    if !target.endpoint.starts_with("unix:///") || target.endpoint.contains(['\n', '\r']) {
        return Err("Container files require a local Unix Docker endpoint.".into());
    }
    Ok(serde_json::to_string(&[&target.name, &target.endpoint])?)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

fn child(directory: &Resource, name: &str) -> Result<Resource> {
    if name.is_empty()
        || name.contains('/')
        || matches!(name, "." | "..")
        || name.chars().any(char::is_control)
    {
        return Err("Choose a single file name.".into());
    }
    let key = format!("{}/{name}", directory.key.trim_end_matches('/'));
    if key.len() > 4096 {
        return Err("Path too long.".into());
    }
    Ok(Resource {
        key,
        ..directory.clone()
    })
}

impl Files {
    async fn resolve(&self) -> Result<ContextEntry> {
        let configured = settings::get::<Settings>()?.context;
        let out = run(
            self.trust,
            images::command(&configured, &["context", "ls", "--format", "json"]),
            None,
        )
        .await?;
        if settings::get::<Settings>()?.context != configured {
            return Err("Docker context changed.".into());
        }
        images::destination(&configured, &out)
            .ok_or_else(|| "Cannot resolve Docker context.".into())
    }

    async fn request<T: DeserializeOwned>(
        &self,
        file: &Resource,
        op: &str,
        revision: &str,
        value: &str,
        limit: usize,
    ) -> Result<T> {
        if file.scheme != "docker"
            || !valid_id(&file.authority)
            || !file.key.starts_with('/')
            || value.len() > LIMIT
        {
            return Err("Expected a container file up to 64 KiB.".into());
        }
        let target = self.resolve().await?;
        if context(&target)? != file.context {
            return Err("Docker context or endpoint changed. Reopen this file.".into());
        }
        let command = images::command(
            "",
            &[
                "--host",
                &target.endpoint,
                "exec",
                "-i",
                &file.authority,
                "python3",
                "-I",
                "-S",
                "-c",
                HELPER,
            ],
        );
        let body = serde_json::to_vec(&(op, &file.key, revision, value, limit))?;
        let output = run(self.trust, command, Some(body)).await?;
        let result: Option<T> = serde_json::from_str(&output).map_err(|_| FAILED)?;
        result.ok_or_else(|| CONFLICT.into())
    }
}

impl Provider for Files {
    async fn stat(&self, file: &Resource) -> Result<Entry> {
        let (revision, bytes, _): (String, u64, String) =
            self.request(file, "stat", "", "", LIMIT).await?;
        Ok(Entry {
            location: file.clone(),
            title: file.key.rsplit('/').next().unwrap_or_default().into(),
            directory: false,
            bytes,
            revision,
        })
    }
    async fn list(&self, directory: &Resource, limit: usize) -> Result<Vec<Entry>> {
        let rows: Vec<(String, bool, u64)> = self.request(directory, "list", "", "", limit).await?;
        if rows.len() > limit {
            return Err("Directory too large.".into());
        }
        rows.into_iter()
            .map(|(title, folder, bytes)| {
                Ok(Entry {
                    location: child(directory, &title)?,
                    title,
                    directory: folder,
                    bytes,
                    revision: String::new(),
                })
            })
            .collect()
    }
    async fn read(&self, file: &Resource, limit: usize) -> Result<VirtualFile> {
        let (revision, bytes, text): (String, usize, String) =
            self.request(file, "read", "", "", limit).await?;
        if text.len() != bytes || bytes > limit {
            return Err(FAILED.into());
        }
        Ok(VirtualFile {
            location: file.clone(),
            title: file.key.rsplit('/').next().unwrap_or_default().into(),
            revision,
            text,
            writable: true,
        })
    }
}

impl Writable for Files {
    async fn save(&self, request: &SaveRequest) -> Result<String> {
        self.request(
            &request.location,
            "save",
            &request.revision,
            &request.text,
            LIMIT,
        )
        .await
    }
    async fn rename(&self, file: &Resource, revision: &str, name: &str) -> Result<Resource> {
        let parent = Resource {
            key: file.key.rsplit_once('/').ok_or(FAILED)?.0.to_owned(),
            ..file.clone()
        };
        let next = child(&parent, name)?;
        if !self
            .request::<bool>(file, "rename", revision, name, LIMIT)
            .await?
        {
            return Err(FAILED.into());
        }
        file.changed()?;
        Ok(next)
    }
    async fn delete(&self, file: &Resource, revision: &str) -> Result<()> {
        if !self
            .request::<bool>(file, "delete", revision, "", LIMIT)
            .await?
        {
            return Err(FAILED.into());
        }
        file.changed()
    }
}

pub(super) fn save(request: SaveRequest) {
    let files = Files {
        trust: workspace::trust(),
    };
    wisp_sdk::spawn(async move {
        let result = files.save(&request).await.map_err(|e| e.to_string());
        if request.finish(result).is_err() {
            ui::error("The save request expired. Check the container before trying again.");
        }
        Ok(())
    });
}

pub(super) fn browse() {
    let files = Files {
        trust: workspace::trust(),
    };
    wisp_sdk::spawn(async move {
        if let Err(error) = files.browse().await {
            ui::error(error.to_string());
        }
        Ok(())
    });
}

async fn choose(title: &str, items: &[PickItem]) -> Option<usize> {
    ui::quick_pick(items, &PickOptions::new().title(title))
        .await?
        .first()
        .copied()
}

impl Files {
    async fn browse(&self) -> Result<()> {
        let target = self.resolve().await?;
        let context = context(&target)?;
        let output = run(
            self.trust,
            images::command(
                "",
                &[
                    "--host",
                    &target.endpoint,
                    "ps",
                    "--no-trunc",
                    "--format",
                    "{{.ID}}",
                ],
            ),
            None,
        )
        .await?;
        let ids: Vec<_> = output.lines().filter(|id| valid_id(id)).take(512).collect();
        if ids.is_empty() {
            return Err("No running containers.".into());
        }
        let items: Vec<_> = ids.iter().map(|id| PickItem::new(*id)).collect();
        let Some(id) = choose(&format!("Browse · {}", target.name), &items)
            .await
            .and_then(|i| ids.get(i))
        else {
            return Ok(());
        };
        if !ui::confirm(&ConfirmOptions::new("Use Python in this container?",format!("{context}\n{id}\nRun the container’s Python 3 to browse and edit files. Writes can affect mounted host files. Only proceed with a trusted container."),"Browse"))?.await {return Ok(())}
        let mut directory = Resource {
            scheme: "docker".into(),
            authority: (*id).into(),
            context,
            key: "/".into(),
        };
        loop {
            let entries = self.list(&directory, 512).await?;
            let items: Vec<_> = entries
                .iter()
                .map(|e| {
                    PickItem::new(&e.title).description(if e.directory {
                        "Directory".into()
                    } else {
                        format!("{} bytes", e.bytes)
                    })
                })
                .collect();
            if items.is_empty() {
                ui::info("No regular files or directories.");
                return Ok(());
            }
            let Some(entry) = choose(&directory.key, &items)
                .await
                .and_then(|i| entries.get(i))
            else {
                return Ok(());
            };
            if entry.directory {
                directory = entry.location.clone();
                continue;
            }
            let file = &entry.location;
            let actions = ["Open", "Rename…", "Delete…"].map(PickItem::new);
            let action = choose(&file.key, &actions).await;
            if action == Some(0) {
                return self.read(file, LIMIT).await?.open();
            }
            let Some(index @ (1 | 2)) = action else {
                return Ok(());
            };
            let revision = self.stat(file).await?.revision;
            let place = format!("{} · {}\n{}", file.context, file.authority, file.key);
            if index == 1 {
                if let Some(name) = ui::input(
                    &InputOptions::new()
                        .title("New file name")
                        .value(&entry.title),
                )
                .await
                    && ui::confirm(&ConfirmOptions::new(
                        "Rename file?",
                        format!("{place}\nNew name · {name}"),
                        "Rename",
                    ))?
                    .await
                {
                    self.rename(file, &revision, &name).await?;
                    ui::info("File renamed.");
                }
            } else if ui::confirm(&ConfirmOptions::new(
                "Permanently delete file?",
                place,
                "Delete",
            ))?
            .await
            {
                self.delete(file, &revision).await?;
                ui::info("File deleted.");
            }
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_never_docker_authorities_or_traversal() {
        assert!(!valid_id("app"));
        assert!(!valid_id(&"a".repeat(12)));
        assert!(!valid_id(&"g".repeat(64)));
        assert!(valid_id(&"a".repeat(64)));
        let directory = Resource {
            scheme: "docker".into(),
            context: "socket".into(),
            authority: "a".repeat(64),
            key: "/dir".into(),
        };
        for name in ["", "..", ".", "../x", "a/b", "\n"] {
            assert!(child(&directory, name).is_err());
        }
        let file = child(&directory, "--name with spaces").unwrap();
        assert_eq!(file.key, "/dir/--name with spaces");
        assert_eq!(file.authority, directory.authority);
    }
}
