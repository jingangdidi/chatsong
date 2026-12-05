use std::{
    path::PathBuf,
    process::{Command, Output},
};
use crate::error::MyError;

pub(super) fn run_output(
    command: &Command,
    path_rules: &[(PathBuf, bool)],
    invocation: &str,
) -> Result<Output, MyError> {
    let mut dirs = Vec::with_capacity(path_rules.len());

    for (path, write) in path_rules {
        let dir = path.canonicalize().map_err(|error| MyError::CommandError {info: format!("resolve directory {}: {error}", path.display())})?;

        if !dir.is_dir() {
            return Err(MyError::ParaError {para: format!("expected a directory: {}", dir.display())});
        }

        dirs.push((dir, *write));
    }

    // 沿用现有规则，拒绝可写父目录覆盖显式只读子目录。
    for (dir, write) in &dirs {
        if *write {
            continue;
        }
        if let Some((parent, _)) = dirs.iter().find(|(parent, writable)| *writable && dir.starts_with(parent)) {
            return Err(MyError::ParaError {para: format!("read-only directory {} is covered by writable rule {}", dir.display(), parent.display())});
        }
    }

    let cwd = match command.get_current_dir() {
        Some(dir) => dir.canonicalize(),
        None => std::env::current_dir(),
    }.map_err(|error| MyError::CommandError {info: format!("resolve working directory for `{invocation}`: {error}")})?;

    let mut sandbox = Command::new("/usr/bin/bwrap");
    sandbox.args(["--ro-bind", "/", "/"]);

    for (dir, write) in &dirs {
        if *write {
            sandbox.arg("--bind").arg(dir).arg(dir);
        }
    }

    sandbox
        .args([
            "--unshare-pid",
            "--unshare-ipc",
            "--new-session",
            "--die-with-parent",
            "--proc", "/proc",
            "--dev", "/dev",
        ])
        .arg("--chdir")
        .arg(cwd)
        .arg("--")
        .arg(command.get_program())
        .args(command.get_args());

    for (key, value) in command.get_envs() {
        match value {
            Some(value) => sandbox.env(key, value),
            None => sandbox.env_remove(key),
        };
    }

    sandbox.output().map_err(|error| MyError::CommandError {info: format!("failed to start `{invocation}` with bubblewrap: {error}")})
}
