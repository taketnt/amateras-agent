use super::{
    deferred::Deferred,
    edit_check::{inline_wait, CheckResult, EditChecks, EditClient, Note},
    reporter::{report_for_file, truncate},
};
use std::{
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};
pub struct Edit {
    pub owner: String,
    pub path: String,
    pub pre: Option<String>,
    pub post: String,
    pub started: Option<Instant>,
    pub budget: Duration,
}
pub fn check_edit(
    queue: Deferred,
    checks: &EditChecks,
    client: Box<dyn EditClient>,
    edit: Edit,
) -> String {
    let Edit {
        owner,
        path,
        pre,
        post,
        started,
        budget,
    } = edit;
    let Ok(abs) = std::path::absolute(path) else {
        return String::new();
    };
    let path = abs.to_string_lossy().into_owned();
    queue.record_write(&path, &post);
    let carry: Vec<_> = queue.take(&owner, &path).into_iter().collect();
    let future = checks.start(
        &path,
        client,
        pre,
        Some(post),
        Some(owner.clone()),
        carry.clone(),
        budget,
    );
    let finish = move |queue: &Deferred,
                       owner: &str,
                       path: &str,
                       result: Option<CheckResult>,
                       late: bool| {
        let result = result.unwrap_or(CheckResult {
            carry,
            ..Default::default()
        });
        if result.superseded {
            return String::new();
        }
        let Some(ds) = result.diagnostics else {
            for n in result.carry {
                queue.post(owner, path, n)
            }
            return String::new();
        };
        let body = report_for_file(path, &ds);
        if body.is_empty() {
            return String::new();
        }
        if late {
            let text=truncate(&format!("LSP diagnostics introduced by your earlier edit of {path} (the language server answered after that tool result returned):\n{body}"),4000);
            queue.post(
                owner,
                path,
                Note {
                    data: text.into(),
                    baseline_text: result.baseline_text,
                },
            );
            String::new()
        } else {
            truncate(
                &format!("\nLSP diagnostics introduced by this edit:\n{body}"),
                4000,
            )
        }
    };
    let Ok(rx) = future else {
        return finish(&queue, &owner, &path, None, false);
    };
    match rx.recv_timeout(inline_wait(started)) {
        Ok(r) => finish(&queue, &owner, &path, Some(r), false),
        Err(RecvTimeoutError::Disconnected) => finish(&queue, &owner, &path, None, false),
        Err(RecvTimeoutError::Timeout) => {
            if !owner.is_empty() {
                let pending = queue.track_pending(&owner);
                std::thread::spawn(move || {
                    let _pending = pending;
                    finish(&queue, &owner, &path, rx.recv().ok(), true);
                });
            }
            String::new()
        }
    }
}
