//! Only user-confirmed project commands go through this module. The
//! regular inventory launcher never receives project-controlled arguments.
use std::path::Path;

use wisp_sdk::{
    Result,
    process::{Process, Signal},
    ui::{self, ConfirmOptions},
    view::{self, Element},
    workspace::{self, Trust},
};

use super::{Docker, Inventory, current, finish, redraw, refresh_rows, reload};

pub(super) struct Launch {
    trust: Trust,
    process: Option<Process>,
}

impl Drop for Launch {
    fn drop(&mut self) {
        // Closing the inventory or switching context also cancels the client.
        if let Some(process) = &self.process
            && process.try_status().is_none()
        {
            let _ = process.kill(Signal::Kill);
        }
    }
}

pub(super) fn controls(ready: bool) -> Element {
    if workspace::trust().is_trusted() {
        view::toolbar([
            view::button("build-project", "Build Dockerfile…").enabled(ready),
            view::button("compose-up", "Compose Up…").enabled(ready),
        ])
    } else {
        view::text("Trust this folder to build its Dockerfile or start its Compose project.")
    }
}

impl Inventory {
    pub(crate) fn trust_changed(&mut self, trust: Trust) {
        if !self.open {
            return;
        }
        if self
            .project
            .as_ref()
            .is_some_and(|launch| launch.trust != trust)
        {
            // The host stops the process group independently. Invalidate
            // all old replies, including a still open confirmation.
            if let Some(mut launch) = self.project.take() {
                launch.process.take();
            }
            self.serial += 1;
            self.busy = false;
            self.selected.clear();
            self.message = "Project operation cancelled after trust changed. Check Docker for resources already created.".into();
            refresh_rows();
        }
        redraw();
    }

    pub(super) fn launch_project(&mut self, id: &str, root: &Path) -> Result<()> {
        let trust = workspace::trust();
        if !trust.is_trusted() || self.context.is_empty() {
            return Ok(());
        }
        let (title, button, args, warning): (_, _, &[&str], _) = match id {
            "build-project" => (
                "Build Dockerfile?",
                "Build",
                &["build", "--file", "./Dockerfile", "."],
                "This sends the build context to the daemon and runs the project's Dockerfile.",
            ),
            "compose-up" => (
                "Start Compose project?",
                "Start",
                &[
                    "compose",
                    "--project-directory",
                    ".",
                    "--file",
                    "./compose.yaml",
                    "up",
                    "--detach",
                ],
                "This can build images, mount host files and recreate services from compose.yaml. Started services keep running after the client exits.",
            ),
            _ => return Ok(()),
        };
        let (serial, context, endpoint) =
            (self.serial, self.context.clone(), self.endpoint.clone());
        let prompt = ui::confirm(&ConfirmOptions::new(
            title,
            format!(
                "{}\nDocker context {context} · {endpoint}\n{warning}",
                root.display()
            ),
            button,
        ))?;
        self.busy = true;
        self.project = Some(Launch {
            trust,
            process: None,
        });
        wisp_sdk::spawn(async move {
            let confirmed = prompt.await;
            if !current(serial) || !trust.is_current() {
                return Ok(());
            }
            if !confirmed {
                finish(serial, |images| images.project = None);
                return Ok(());
            }
            if !super::verify(serial, &context).await || !trust.is_current() {
                return Ok(());
            }
            let cmd = super::command(&context, args);
            // The host checks the original revision again at dispatch.
            let process = match trust.spawn(cmd) {
                Ok(p) => p,
                Err(error) => {
                    finish(serial, |images| {
                        images.project = None;
                        images.message =
                            "Could not launch project command. Check trust and Docker.".into();
                    });
                    return Err(error);
                }
            };
            let mut output = process.output();
            wisp_sdk::with_plugin(|d: &mut Docker| {
                let images = &mut d.images;
                if let Some(launch) = &mut images.project {
                    launch.process = Some(process);
                    images.message = format!("Running docker {}…", args[0]);
                    redraw();
                }
            });
            while output.next().await.is_some() {}
            if !current(serial) || !trust.is_current() {
                return Ok(());
            }
            let success = wisp_sdk::with_plugin(|d: &mut Docker| {
                d.images
                    .project
                    .take()
                    .and_then(|mut launch| launch.process.take())
                    .and_then(|p| p.try_status())
                    .is_some_and(|s| s.success())
            })
            .unwrap_or(false);
            if success {
                reload(serial, vec![format!("Completed docker {}", args[0])]);
            } else {
                finish(serial, |images| {
                    images.message =
                        "Project command failed. Check the configuration and Docker daemon.".into()
                });
            }
            Ok(())
        });
        Ok(())
    }
}
