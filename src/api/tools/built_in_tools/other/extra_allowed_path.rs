use std::collections::{hash_map::Entry, HashMap};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use once_cell::sync::Lazy;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    error::MyError,
    parse_paras::get_allowed_path,
    tools::{
        parse_tool_args,
        ArgFixSpec,
        built_in_tools::BuiltIn,
    },
};

/// 动态增加的允许路径
/// HashMap 的 key 为 normalized_path，用于路径去重和查找
static EXTRA_ALLOWED_PATHS: Lazy<RwLock<HashMap<PathBuf, ExtraAllowedPath>>> = Lazy::new(|| { RwLock::new(HashMap::new()) });

/// 一个动态允许路径
#[derive(Debug, Clone)]
struct ExtraAllowedPath {
    /// 用户指定的路径字符串
    /// 例如：./data、C:\Users\test\data
    specified_path: String,

    /// 绝对路径
    absolute_path: PathBuf,

    /// 规范化后的路径
    /// 该路径同时作为 EXTRA_ALLOWED_PATHS 的 HashMap key
    normalized_path: PathBuf,
}

/// 将 Vec<String> 转换成 ExtraAllowedPath
fn resolve_allowed_paths(paths: &[String]) -> Result<Vec<ExtraAllowedPath>, MyError> {
    let mut result = Vec::new();

    for path in paths {
        let specified_path = path.trim();

        if specified_path.is_empty() {
            continue
        }

        let resolved_paths = get_allowed_path(specified_path)?;

        for (absolute_path, normalized_path) in resolved_paths {
            result.push(ExtraAllowedPath {
                specified_path: specified_path.to_string(),
                absolute_path,
                normalized_path,
            });
        }
    }

    Ok(result)
}

/// 判断一个路径是否位于动态允许目录中
/// ```text
/// /tmp/project
/// /tmp/project/file.txt
/// ```
/// 都会匹配允许目录 `/tmp/project`
pub fn is_extra_path_allowed(normalized_path: &Path) -> bool {
    let allowed_paths = EXTRA_ALLOWED_PATHS
        .read()
        .expect("EXTRA_ALLOWED_PATHS lock poisoned");

    allowed_paths.keys().any(|allowed_path| {normalized_path == *allowed_path || normalized_path.starts_with(allowed_path)})
}

/// tool 参数
#[derive(Debug, Deserialize)]
pub struct Params {
    /// 要增加的路径
    pub add_paths: Vec<String>,

    /// 要移除的路径
    pub remove_paths: Vec<String>,

    /// 是否查看当前已增加的路径
    pub list_paths: bool,
}

/// 增加、移除和查看动态允许路径的 tool
pub struct ExtraAllowedPaths;

impl ExtraAllowedPaths {
    pub fn new() -> Self {
        Self
    }
}

impl BuiltIn for ExtraAllowedPaths {
    /// tool 名称
    fn name(&self) -> String {
        "extra_allowed_paths".to_string()
    }

    /// tool 描述。
    fn description(&self) -> String {
        "Add or remove dynamically allowed directory paths and optionally list all currently added paths.".to_string()
    }

    /// tool schema。
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "add_paths": {
                    "type": "array",
                    "items": {
                        "type": "string"
                    },
                    "description": "Paths to add to the dynamic allowed-path list."
                },
                "remove_paths": {
                    "type": "array",
                    "items": {
                        "type": "string"
                    },
                    "description": "Paths to remove from the dynamic allowed-path list."
                },
                "list_paths": {
                    "type": "boolean",
                    "description": "Whether to list all currently added dynamic allowed paths."
                }
            },
            "required": [
                "add_paths",
                "remove_paths",
                "list_paths"
            ]
        })
    }

    /// 执行 tool
    fn run(&self, args: &str) -> Result<(String, Option<String>), MyError> {
        let params: Params = parse_tool_args(args, ArgFixSpec {array_fields: Some(vec!["add_paths".to_string(), "remove_paths".to_string()]), object_fields: None})?;

        let paths_to_add = resolve_allowed_paths(&params.add_paths)?;

        let paths_to_remove = resolve_allowed_paths(&params.remove_paths)?;

        let mut allowed_paths = EXTRA_ALLOWED_PATHS
            .write()
            //.expect("EXTRA_ALLOWED_PATHS lock poisoned");
            .map_err(|e| MyError::OtherError{info: format!("EXTRA_ALLOWED_PATHS lock poisoned: {}", e)})?;

        let mut added_paths = Vec::new();
        let mut removed_paths = Vec::new();

        // 增加路径
        // 使用 normalized_path 作为 HashMap key
        // 如果 normalized_path 已经存在，则不会重复添加
        for path in paths_to_add {
            let key = path.normalized_path.clone();

            if let Entry::Vacant(entry) = allowed_paths.entry(key) {
                added_paths.push(path.specified_path.clone());
                entry.insert(path);
            }
        }

        // 移除路径
        // 相对路径、绝对路径只要最终 normalized_path 相同，就可以移除同一个路径
        for path in paths_to_remove {
            let key = path.normalized_path;

            if let Some(old_path) = allowed_paths.remove(&key) {
                removed_paths.push(old_path.specified_path);
            }
        }

        let mut output = Vec::new();

        if !added_paths.is_empty() {
            output.push(format!("Added paths:\n{}", added_paths.join("\n")));
        }

        if !removed_paths.is_empty() {
            output.push(format!("Removed paths:\n{}", removed_paths.join("\n")));
        }

        if params.list_paths {
            let mut current_paths: Vec<&ExtraAllowedPath> = allowed_paths.values().collect();

            // HashMap 没有固定顺序，输出前排序
            current_paths.sort_by(|a, b| {a.normalized_path.cmp(&b.normalized_path)});

            if current_paths.is_empty() {
                output.push("Currently added paths: none".to_string());
            } else {
                let current = current_paths
                    .iter()
                    .map(|path| {
                        format!(
                            "specified_path: {}\nabsolute_path: {}\nnormalized_path: {}",
                            path.specified_path,
                            path.absolute_path.display(),
                            path.normalized_path.display()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");

                output.push(format!("Currently added paths:\n{}", current
                ));
            }
        }

        if output.is_empty() {
            output.push("No path changes were made.".to_string());
        }

        Ok((output.join("\n\n"), None))
    }

    /// 是否需要人工确认
    fn get_approval(&self, args: &str, _info: Option<String>, is_en: bool) -> Result<Option<String>, MyError> {
        let params: Params = parse_tool_args(args, ArgFixSpec {array_fields: Some(vec!["add_paths".to_string(), "remove_paths".to_string(), ]), object_fields: None})?;

        // 仅查看当前允许路径，不涉及修改，不需要人工确认
        if params.add_paths.is_empty() && params.remove_paths.is_empty() {
            return Ok(None);
        }

        let add_paths = if params.add_paths.is_empty() {
            "none".to_string()
        } else {
            params.add_paths.join(", ")
        };

        let remove_paths = if params.remove_paths.is_empty() {
            "none".to_string()
        } else {
            params.remove_paths.join(", ")
        };

        if is_en {
            Ok(Some(format!(
                "Do you allow calling the extra_allowed_paths tool?\n\
                 Paths to add: {}\n\
                 Paths to remove: {}\n",
                add_paths,
                remove_paths
            )))
        } else {
            Ok(Some(format!(
                "是否允许调用 extra_allowed_paths 工具？\n\
                 要添加的路径：{}\n\
                 要移除的路径：{}\n",
                add_paths,
                remove_paths
            )))
        }
    }
}
