use std::{
    path::PathBuf,
    process::{Command, Output},
};

use crate::error::MyError;

pub(super) fn run_output(command: &Command, path_rules: &[(PathBuf, bool)], invocation: &str) -> Result<Output, MyError> {
    let mut dirs = Vec::with_capacity(path_rules.len());

    for (path, write) in path_rules {
        let dir = path.canonicalize().map_err(|error| MyError::CommandError {info: format!("resolve directory {}: {error}", path.display())})?;

        if !dir.is_dir() {
            return Err(MyError::ParaError {para: format!("expected a directory: {}", dir.display())});
        }
        dirs.push((dir, *write));
    }

    // 和 Linux 一致，拒绝可写父目录覆盖显式只读子目录
    for (dir, write) in &dirs {
        if *write {
            continue;
        }
        if let Some((parent, _)) = dirs.iter().find(|(p, w)| *w && dir.starts_with(p)) {
            return Err(MyError::ParaError {para: format!("read-only directory {} is covered by writable rule {}", dir.display(), parent.display())});
        }
    }

    // 只限制直接文件写入。没有任何可写目录时仍然启动沙箱
    let mut profile = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
    let mut sandbox = Command::new("/usr/bin/sandbox-exec");

    // 规则中只有程序生成的参数名。路径作为独立的 -D 参数传递
    for (i, (dir, write)) in dirs.iter().enumerate() {
        if !*write {
            continue;
        }
        let path = dir.to_str().ok_or_else(|| MyError::ParaError {para: format!("non-UTF-8 sandbox path: {}", dir.display())})?;
        sandbox.arg("-D").arg(format!("RW_{i}={path}"));
        profile.push_str(&format!("(allow file-write* (subpath (param \"RW_{i}\")))\n"));
    }

    // 不允许删除或重命名授权根目录本身，目录内部仍可正常增删
    for (i, (_, write)) in dirs.iter().enumerate() {
        if *write {
            profile.push_str(&format!("(deny file-write-unlink (literal (param \"RW_{i}\")))\n"));
        }
    }

    sandbox
        .arg("-p")
        .arg(profile)
        .arg("--")
        .arg(command.get_program())
        .args(command.get_args());

    if let Some(cwd) = command.get_current_dir() {
        sandbox.current_dir(cwd);
    }
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => sandbox.env(key, value),
            None => sandbox.env_remove(key),
        };
    }

    sandbox.output().map_err(|error| MyError::CommandError {info: format!("failed to start `{invocation}` with sandbox-exec: {error}")})
}
