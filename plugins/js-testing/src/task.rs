use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wisp_sdk::{
    Result,
    process::{Command, Pipe, Process},
    workspace::{self, Trust},
};

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

/// One job runs selectors serially. Cancellation stops the current child
/// and prevents any later selector or obsolete reply from reaching Testing.
pub struct Job {
    trust: Trust,
    cancelled: Cell<bool>,
    child: RefCell<Option<Rc<Process>>>,
}
impl Job {
    pub(crate) fn new() -> Self {
        Self {
            trust: workspace::trust(),
            cancelled: Cell::new(false),
            child: RefCell::default(),
        }
    }
    pub(crate) fn cancel(&self) {
        if !self.cancelled.replace(true)
            && let Some(child) = self.child.take()
            && child.try_status().is_none()
        {
            let _ = child.terminate();
        }
    }
    pub fn stopped(&self) -> bool {
        self.cancelled.get() || !self.trust.is_trusted() || !self.trust.is_current()
    }
    pub async fn capture(&self, command: Command) -> Result<Output> {
        if self.stopped() {
            return Err("Cancelled.".into());
        }
        let process = Rc::new(command.spawn()?);
        self.child.replace(Some(process.clone()));
        let mut output = process.output();
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let mut overflow = false;
        while let Some(chunk) = output.next().await {
            if stdout.len() + stderr.len() + chunk.bytes.len() > 16 * 1024 * 1024 {
                if !overflow {
                    let _ = process.terminate();
                }
                overflow = true;
                continue;
            }
            if matches!(chunk.pipe, Pipe::Stdout) {
                stdout.extend(chunk.bytes);
            } else {
                stderr.extend(chunk.bytes);
            }
        }
        let status = process.wait().await;
        self.child.take();
        if overflow {
            return Err("Runner output exceeded 16 MiB.".into());
        }
        if self.stopped() {
            return Err("Cancelled.".into());
        }
        Ok(Output {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            success: status.success(),
        })
    }
}
