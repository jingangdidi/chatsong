use serde::Deserialize; // Serialize
use serde_json::{json, Value}; // https://docs.rs/serde_json/latest/serde_json/enum.Value.html
use tracing::{event, Level};

use crate::{
    error::MyError,
    tools::{
        parse_tool_args,
        ArgFixSpec,
        built_in_tools::{
            BuiltIn,
            filesystem::utils::search_files_helper,
        },
    },
};

/// params for integer search_files
#[derive(Deserialize)]
struct Params {
    root_path:        String,
    include_pattern:  String,
    #[serde(default)]
    exclude_patterns: Option<Vec<String>>,
}

/// built-in tool
pub struct SearchFiles;

impl SearchFiles {
    /// new
    pub fn new() -> Self {
        SearchFiles
    }
}

impl BuiltIn for SearchFiles {
    /// get tool name
    fn name(&self) -> String {
        "search_files".to_string()
    }

    /// get tool description
    fn description(&self) -> String {
        "WARNING: Searching a large directory tree can be very slow. If you are unsure where to search, use list_directory to inspect the directory structure first, then set root_path to the smallest relevant directory. Recursively search for files and directories matching a pattern. Searches through all subdirectories from the starting path. The search is case-insensitive and matches partial names. Returns full paths to all matching items. Great for finding files when you don't know their exact location. Only searches within allowed directories.".to_string()
    }

    /// get tool schema
    fn schema(&self) -> Value {
        json!({
            "properties": {
                "root_path": {
                    "type": "string",
                    "description": "The directory path to search in. Do not use a large project root, home directory, or drive unless absolutely necessary. Inspect the directory structure first.",
                },
                "include_pattern": {
                    "type": "string",
                    "description": "The file glob pattern to match (e.g., \"*.rs\").",
                },
                "exclude_patterns": {
                    "type": ["array", "null"],
                    "items": {"type": "string"},
                    "description": "Optional list of patterns to exclude from the search.",
                },
            },
            "required": ["root_path", "include_pattern", "exclude_patterns"],
            "type": "object",
        })
    }

    /// run tool
    fn run(&self, args: &str) -> Result<(String, Option<String>), MyError> {
        event!(Level::INFO, "search files: {}", args);
        //let params: Params = serde_json::from_str(args).map_err(|e| MyError::SerdeJsonFromStrError{error: e})?;
        let params: Params = parse_tool_args(args, ArgFixSpec{ array_fields: Some(vec!["exclude_patterns".to_string()]), object_fields: None })?;
        let list = search_files_helper(&params.root_path.replace("\\", "/"), params.include_pattern, params.exclude_patterns)?;
        let result = if !list.is_empty() {
            list.iter()
                .map(|entry| entry.path().display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            "No matches found".to_string()
        };
        Ok((result, None))
    }

    /// get approval message
    fn get_approval(&self, args: &str, info: Option<String>, is_en: bool) -> Result<Option<String>, MyError> {
        //let params: Params = serde_json::from_str(args).map_err(|e| MyError::SerdeJsonFromStrError{error: e})?;
        let params: Params = parse_tool_args(args, ArgFixSpec{ array_fields: None, object_fields: None })?;
        if is_en {
            //Ok(Some(format!("Do you allow calling the write_file tool to create {} or completely overwrite this file?{}\n{}", params.file_path, info.unwrap_or_default(), params.content)))
            Ok(Some(format!("Do you allow calling the search_files tool to search this path: {}?\n{}", params.root_path, info.unwrap_or_default())))
        } else {
            //Ok(Some(format!("是否允许调用 write_file 工具创建 {}，或覆盖已有的这个文件？{}\n{}", params.file_path, info.unwrap_or_default(), params.content)))
            Ok(Some(format!("是否允许调用 search_files 工具对这个路径进行搜索: {}？\n{}", params.root_path, info.unwrap_or_default())))
        }
    }
}
