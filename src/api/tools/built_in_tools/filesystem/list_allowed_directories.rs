use serde_json::{json, Value}; // https://docs.rs/serde_json/latest/serde_json/enum.Value.html

use crate::{
    error::MyError,
    parse_paras::PARAS,
    tools::built_in_tools::{
        BuiltIn,
        other::extra_allowed_path::get_extra_allowed_paths,
    },
};

/// built-in tool
pub struct ListAllowedDirectories;

impl ListAllowedDirectories {
    /// new
    pub fn new() -> Self {
        ListAllowedDirectories
    }
}

impl BuiltIn for ListAllowedDirectories {
    /// get tool name
    fn name(&self) -> String {
        "list_allowed_directories".to_string()
    }

    /// get tool description
    fn description(&self) -> String {
        "Returns a list of directories that the server has permission to access Subdirectories within these allowed directories are also accessible. Use this to identify which directories and their nested paths are available before attempting to access files.".to_string()
    }

    /// get tool schema
    fn schema(&self) -> Value {
        json!({
            "properties": {},
            "required": [],
            "type": "object",
        })
    }

    /// run tool
    fn run(&self, _args: &str) -> Result<(String, Option<String>), MyError> {
        let allowed_directories = PARAS
            .allowed_path
            .iter()
            .map(|entry| {
                let tmp = entry.1.display().to_string();
                if tmp.starts_with(r"\\?\") {
                    tmp.strip_prefix(r"\\?\").unwrap().to_string()
                } else {
                    tmp
                }
            })
            .collect::<Vec<_>>();

        let extra_allowed_directories = get_extra_allowed_paths()
            .iter()
            .map(|path| {
                let tmp = path.display().to_string();
                if tmp.starts_with(r"\\?\") {
                    tmp.strip_prefix(r"\\?\").unwrap().to_string()
                } else {
                    tmp
                }
            })
            .collect::<Vec<_>>();

        let mut output = format!("allowed directories:\n{}", allowed_directories.join("\n"));

        if !extra_allowed_directories.is_empty() {
            output.push_str(&format!("\n\nextra allowed directories:\n{}", extra_allowed_directories.join("\n")));
        }

        Ok((output, None))
    }

    /// get approval message
    fn get_approval(&self, _args: &str, _info: Option<String>, _is_en: bool) -> Result<Option<String>, MyError> {
        Ok(None)
    }
}
