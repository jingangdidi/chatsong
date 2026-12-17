pub mod run_command;
pub mod run_script;

pub use run_command::RunCommand;
pub use run_script::RunScript;

use std::process::{Command, Output};
use crate::error::MyError;

#[cfg(all(target_os = "linux", feature = "run-x-linux-landlock", feature = "run-x-linux-bwrap"))]
compile_error!("Choose exactly one Linux sandbox backend: run-x-linux-landlock or run-x-linux-bwrap");

#[cfg(any(
    all(target_os = "linux", any(feature = "run-x-linux-landlock", feature = "run-x-linux-bwrap")),
    all(target_os = "macos", feature = "run-x-macos-seatbelt"),
))]
use super::other::get_extra_allowed_path_rules;

#[cfg(all(target_os = "linux", any(feature = "run-x-linux-landlock", feature = "run-x-linux-bwrap")))]
#[cfg_attr(feature = "run-x-linux-bwrap", path = "linux-bwrap.rs")]
#[cfg_attr(not(feature = "run-x-linux-bwrap"), path = "linux-landlock.rs")]
mod linux;

#[cfg(all(target_os = "macos", feature = "run-x-macos-seatbelt"))]
#[path = "macos-seatbelt.rs"]
mod macos;

fn run_output(command: &mut Command, invocation: &str) -> Result<Output, MyError> {
    #[cfg(all(target_os = "linux", any(feature = "run-x-linux-landlock", feature = "run-x-linux-bwrap")))]
    let output = {
        let path_rules = get_extra_allowed_path_rules()?;
        linux::run_output(command, &path_rules, invocation)?
    };

    #[cfg(all(target_os = "macos", feature = "run-x-macos-seatbelt"))]
    let output = {
        let path_rules = get_extra_allowed_path_rules()?;
        macos::run_output(command, &path_rules, invocation)?
    };

    #[cfg(not(any(
        all(target_os = "linux", any(feature = "run-x-linux-landlock", feature = "run-x-linux-bwrap")),
        all(target_os = "macos", feature = "run-x-macos-seatbelt")
    )))]
    let output = command.output().map_err(|error| MyError::CommandError {info: format!("failed to execute `{invocation}`: {error:?}")})?;

    if output.status.success() {
        return Ok(output);
    }

    let info = format!("execute `{invocation}` failed with status: {}", output.status);

    #[cfg(any(
        all(target_os = "linux", any(feature = "run-x-linux-landlock", feature = "run-x-linux-bwrap")),
        all(target_os = "macos", feature = "run-x-macos-seatbelt")
    ))]
    let info = {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            info
        } else {
            format!("{info}\n{stderr}")
        }
    };

    Err(MyError::CommandError { info })
}
