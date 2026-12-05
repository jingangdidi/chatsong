use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Output},
};
use landlock::{
    AccessFs, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset,
    RulesetAttr, RulesetCreatedAttr, ABI,
};
use crate::error::MyError;

fn command_error(info: impl Into<String>) -> MyError {
    MyError::CommandError { info: info.into() }
}

fn prepare_write_rules(path_rules: &[(PathBuf, bool)]) -> Result<OwnedFd, MyError> {
    let mut dirs = Vec::with_capacity(path_rules.len());

    for (path, write) in path_rules {
        let dir = path.canonicalize().map_err(|error| {command_error(format!("resolve directory {}: {error}", path.display()))})?;

        if !dir.is_dir() {
            return Err(MyError::ParaError {para: format!("expected a directory: {}", dir.display())});
        }

        dirs.push((dir, *write));
    }

    // 可写父目录会覆盖只读子目录，遇到这种配置时返回错误。
    for (dir, write) in &dirs {
        if *write {
            continue;
        }

        if let Some((parent, _)) = dirs.iter().find(|(parent, writable)| *writable && dir.starts_with(parent)) {
            return Err(MyError::ParaError {para: format!("read-only directory {} is covered by writable rule {}", dir.display(), parent.display())});
        }
    }

    let write_access = AccessFs::from_write(ABI::V3);
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(write_access)
        .map_err(|error| command_error(format!("configure Landlock write rights: {error}")))?
        .create()
        .map_err(|error| command_error(format!("create Landlock ruleset: {error}")))?;

    for (dir, write) in &dirs {
        if *write {
            let fd = PathFd::new(dir).map_err(|error| {command_error(format!("open Landlock directory {}: {error}", dir.display()))})?;

            ruleset = ruleset
                .add_rule(PathBeneath::new(fd, write_access))
                .map_err(|error| {command_error(format!("allow writes under {}: {error}", dir.display()))})?;
        }
    }

    Option::<OwnedFd>::from(ruleset).ok_or_else(|| command_error("Landlock did not create a ruleset file descriptor"))
}

pub(super) fn run_output(
    command: &mut Command,
    path_rules: &[(PathBuf, bool)],
    invocation: &str,
) -> Result<Output, MyError> {
    let ruleset_fd = prepare_write_rules(path_rules)?;

    // SAFETY: 父进程已准备好规则和 FD。回调只做系统调用，失败时读取 errno。错误格式化在父进程中完成
    unsafe {
        command.pre_exec(move || {
            let zero: libc::c_ulong = 0;

            if libc::syscall(
                libc::SYS_prctl,
                libc::PR_SET_NO_NEW_PRIVS as libc::c_ulong,
                1 as libc::c_ulong,
                zero,
                zero,
                zero,
            ) == -1
            {
                return Err(io::Error::last_os_error());
            }

            if libc::syscall(
                libc::SYS_landlock_restrict_self,
                ruleset_fd.as_raw_fd() as libc::c_long,
                zero,
            ) == -1
            {
                return Err(io::Error::last_os_error());
            }

            Ok(())
        });
    }

    command.output().map_err(|error| {command_error(format!("failed to apply Landlock or start `{invocation}`: {error}"))})
}
