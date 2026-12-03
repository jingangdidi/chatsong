use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use uuid::Uuid;

use crate::{
    error::MyError,
    tools::MyTools,
};

//mod sum;
pub mod filesystem;
#[cfg(feature = "tree-sitter")]
pub mod codebase;
pub mod web;
pub mod run_x;
pub mod hacker_news;
pub mod schedule;
pub mod sub_agent;
pub mod image;
pub mod other;
pub mod goal;
pub mod memory;
pub mod chat_log;
pub mod deepseek;

//use sum::Sum;
use filesystem::{
    CalculateDirectorySize,
    CreateDirectory,
    DirectoryTree,
    EditFile,
    GetFileInfo,
    ListAllowedDirectories,
    ListDirectory,
    ListDirectoryWithSizes,
    LoadImage,
    HeadFile,
    Mermaid,
    Md5Sum,
    MoveFile,
    ReadFile,
    ReadMultipleFiles,
    SearchFiles,
    SearchFilesContent,
    TailFile,
    UnzipFile,
    WriteFile,
    ZipDirectory,
    ZipFiles,
};

#[cfg(feature = "screen-capture")]
use filesystem::ScreenCapture;

#[cfg(feature = "tree-sitter")]
use codebase::{
    GetCodebaseFileTree,
    SearchCodeSignature,
    GrepCodeSignature,
    GetAllCallers,
    GetMethods,
    GetCodeSignature,
};
use web::GetWebPageContent;
use run_x::{
    RunCommand,
    RunScript,
};
use image::{
    EditImage,
    ImageGeneration,
};
use other::{
    Timestamp,
    ExtraAllowedPaths,
};
#[cfg(feature = "systemone-code-search")]
use other::CodeSearch;

use hacker_news::HackerNews;
use schedule::{
    SimpleScheduleTask,
    ComplexScheduleTask,
};
use sub_agent::SubAgent;
use goal::UpdateGoalStatus;
use memory::GetAllMemory;
use chat_log::LoadChatLog;
use deepseek::{
    DeepseekSearch,
    DeepseekFetch,
    DeepseekOcr,
    DeepseekAsr,
    DeepseekTts,
};

/// trait for built-in tools
pub trait BuiltIn: Send + Sync {
    /// get tool name
    fn name(&self) -> String;

    /// get tool description
    fn description(&self) -> String;

    /// get tool schema
    fn schema(&self) -> Value;

    /// run tool
    fn run(&self, args: &str) -> Result<(String, Option<String>), MyError>;

    /// get approval message
    fn get_approval(&self, args: &str, info: Option<String>, is_en: bool) -> Result<Option<String>, MyError>;
}

/// tool group
#[derive(Clone, Hash, Eq, PartialEq)]
pub enum Group {
    FileSystem,
    ReadOnly,
    #[cfg(feature = "tree-sitter")]
    Codebase,
    Web,
    RunX,
    Image,
    HackerNews,
    ScheduleTask,
    SubAgent,
    UpdateGoalStatus,
    Memory,
    ChatLog,
    Deepseek,
    Other,
}

impl Group {
    pub fn to_string(&self) -> String {
        match self {
            Group::FileSystem => "file system".to_string(),
            Group::ReadOnly => "read only".to_string(),
            #[cfg(feature = "tree-sitter")]
            Group::Codebase => "codebase".to_string(),
            Group::Web => "web".to_string(),
            Group::RunX => "run_x".to_string(),
            Group::Image => "image".to_string(),
            Group::HackerNews => "Hacker News".to_string(),
            Group::ScheduleTask => "schedule task".to_string(),
            Group::SubAgent => "sub-agent".to_string(),
            Group::UpdateGoalStatus => "Update Goal Status".to_string(),
            Group::Memory => "memory".to_string(),
            Group::ChatLog => "chat log".to_string(),
            Group::Deepseek => "DeepSeek".to_string(),
            Group::Other => "other".to_string(),
        }
    }

    fn from_str(g: &str) -> Result<Self, MyError> {
        match g {
            "file system" => Ok(Group::FileSystem),
            "read only" => Ok(Group::ReadOnly),
            #[cfg(feature = "tree-sitter")]
            "codebase" => Ok(Group::Codebase),
            "web" => Ok(Group::Web),
            "run_x" => Ok(Group::RunX),
            "image" => Ok(Group::Image),
            "Hacker News" => Ok(Group::HackerNews),
            "schedule task" => Ok(Group::ScheduleTask),
            "sub-agent" => Ok(Group::SubAgent),
            "Update Goal Status" => Ok(Group::UpdateGoalStatus),
            "memory" => Ok(Group::Memory),
            "chat log" => Ok(Group::ChatLog),
            "DeepSeek" => Ok(Group::Deepseek),
            "other" => Ok(Group::Other),
            _ => Err(MyError::OtherError{info: format!("can not convert \"{}\" to Group", g)})
        }
    }
}

/// single built-in tool
pub struct SingleBuiltInTool {
    pub tool: Arc<dyn BuiltIn>, // struct impl BuiltIn
    pub group: Group,
}

/// all built-in tools
pub struct BuiltInTools {
    pub id_map: HashMap<String, SingleBuiltInTool>, // key: tool id, value: SingleBuiltInTool
    pub groups: HashSet<Group>, // tool groups
}

impl BuiltInTools {
    /// create BuiltInTools
    pub fn new() -> Result<Self, MyError> {
        let tools: Vec<(Arc<dyn BuiltIn>, Group)> = vec![
            //(Arc::new(Sum::new()), Group::Calculate),
            //(Arc::new(Subtract::new()), Group::Calculate),
            // file system
            (Arc::new(CalculateDirectorySize::new()), Group::FileSystem),
            (Arc::new(CreateDirectory::new()), Group::FileSystem),
            (Arc::new(DirectoryTree::new()), Group::FileSystem),
            (Arc::new(EditFile::new()), Group::FileSystem),
            (Arc::new(GetFileInfo::new()), Group::FileSystem),
            (Arc::new(ListAllowedDirectories::new()), Group::FileSystem),
            (Arc::new(ListDirectory::new()), Group::FileSystem),
            (Arc::new(ListDirectoryWithSizes::new()), Group::FileSystem),
            (Arc::new(LoadImage::new()), Group::FileSystem),
            (Arc::new(HeadFile::new()), Group::FileSystem),
            (Arc::new(Mermaid::new()), Group::FileSystem),
            (Arc::new(Md5Sum::new()), Group::FileSystem),
            (Arc::new(MoveFile::new()), Group::FileSystem),
            (Arc::new(ReadFile::new()), Group::FileSystem),
            (Arc::new(ReadMultipleFiles::new()), Group::FileSystem),
            #[cfg(feature = "screen-capture")]
            (Arc::new(ScreenCapture::new()), Group::FileSystem),
            (Arc::new(SearchFiles::new()), Group::FileSystem),
            (Arc::new(SearchFilesContent::new()), Group::FileSystem),
            (Arc::new(TailFile::new()), Group::FileSystem),
            (Arc::new(UnzipFile::new()), Group::FileSystem),
            (Arc::new(WriteFile::new()), Group::FileSystem),
            (Arc::new(ZipDirectory::new()), Group::FileSystem),
            (Arc::new(ZipFiles::new()), Group::FileSystem),
            // file system (read only)
            (Arc::new(CalculateDirectorySize::new()), Group::ReadOnly),
            (Arc::new(DirectoryTree::new()), Group::ReadOnly),
            (Arc::new(GetFileInfo::new()), Group::ReadOnly),
            (Arc::new(ListAllowedDirectories::new()), Group::ReadOnly),
            (Arc::new(ListDirectory::new()), Group::ReadOnly),
            (Arc::new(ListDirectoryWithSizes::new()), Group::ReadOnly),
            (Arc::new(HeadFile::new()), Group::ReadOnly),
            (Arc::new(ReadFile::new()), Group::ReadOnly),
            (Arc::new(ReadMultipleFiles::new()), Group::ReadOnly),
            (Arc::new(SearchFiles::new()), Group::ReadOnly),
            (Arc::new(SearchFilesContent::new()), Group::ReadOnly),
            (Arc::new(TailFile::new()), Group::ReadOnly),
            // codebase
            #[cfg(feature = "tree-sitter")]
            (Arc::new(GetCodebaseFileTree::new()), Group::Codebase),
            #[cfg(feature = "tree-sitter")]
            (Arc::new(SearchCodeSignature::new()), Group::Codebase),
            #[cfg(feature = "tree-sitter")]
            (Arc::new(GrepCodeSignature::new()), Group::Codebase),
            #[cfg(feature = "tree-sitter")]
            (Arc::new(GetAllCallers::new()), Group::Codebase),
            #[cfg(feature = "tree-sitter")]
            (Arc::new(GetMethods::new()), Group::Codebase),
            #[cfg(feature = "tree-sitter")]
            (Arc::new(GetCodeSignature::new()), Group::Codebase),
            // web
            (Arc::new(GetWebPageContent::new()), Group::Web),
            // run_x
            (Arc::new(RunCommand::new()), Group::RunX),
            (Arc::new(RunScript::new()), Group::RunX),
            // image
            (Arc::new(EditImage::new()), Group::Image),
            (Arc::new(ImageGeneration::new()), Group::Image),
            // Hacker News
            (Arc::new(HackerNews::new()), Group::HackerNews),
            // schedule task
            (Arc::new(SimpleScheduleTask::new()), Group::ScheduleTask),
            (Arc::new(ComplexScheduleTask::new()), Group::ScheduleTask),
            // sub-agent
            (Arc::new(SubAgent::new()), Group::SubAgent),
            // Update Goal Status
            (Arc::new(UpdateGoalStatus::new()), Group::UpdateGoalStatus),
            // memory
            (Arc::new(GetAllMemory::new()), Group::Memory),
            // chat log
            (Arc::new(LoadChatLog::new()), Group::ChatLog),
            // DeepSeek
            (Arc::new(DeepseekSearch::new()), Group::Deepseek),
            (Arc::new(DeepseekFetch::new()), Group::Deepseek),
            (Arc::new(DeepseekOcr::new()), Group::Deepseek),
            (Arc::new(DeepseekAsr::new()), Group::Deepseek),
            (Arc::new(DeepseekTts::new()), Group::Deepseek),
            // other
            (Arc::new(Timestamp::new()), Group::Other),
            #[cfg(feature = "systemone-code-search")]
            (Arc::new(CodeSearch::new()), Group::Other),
            (Arc::new(ExtraAllowedPaths::new()), Group::Other),
        ];
        let mut id_map: HashMap<String, SingleBuiltInTool> = HashMap::new(); // key: tool id, value: SingleBuiltInTool
        let mut groups: HashSet<Group> = HashSet::new(); // tool groups
        for (tool, group) in tools {
            // check name length must <= 26
            if tool.name().chars().count() > 26 {
                return Err(MyError::OtherError{info: format!("tool name \"{}\" length must <= 26", tool.name())})
            }
            let tmp_uuid = Uuid::new_v4().to_string();
            id_map.insert(tmp_uuid[0..8].to_string(), SingleBuiltInTool{tool, group: group.clone()});
            groups.insert(group);
        }
        Ok(Self{id_map, groups})
    }

    /// select tools by group
    pub fn select_tools_by_group(&self, group: &str) -> Result<Vec<String>, MyError> {
        let group = Group::from_str(group)?;
        let mut selected_tools: Vec<String> = Vec::new();
        for (id, value) in &self.id_map {
            if value.group == group {
                selected_tools.push(id.clone());
            }
        }
        Ok(selected_tools)
    }
}

impl MyTools for BuiltInTools {
    /// run function
    fn run(&self, id: &str, args: &str) -> Result<(String, Option<String>), MyError> {
        match self.id_map.get(id) {
            Some(t) => t.tool.run(args),
            None => Err(MyError::ToolNotExistError{id: id.to_string(), info: "BuiltInTools::run()".to_string()}),
        }
    }

    /// get all selected tools name (name format: `name__id`, max name length is 26), description and schema
    fn get_desc_and_schema(&self, selected_tools: Vec<String>) -> Vec<(String, String, Value)> {
        self.id_map.iter().filter(|(k, _)| selected_tools.contains(&k)).map(|(k, v)| (format!("{}__{}", v.tool.name(), k), v.tool.description(), v.tool.schema())).collect()
    }

    /// select all tools, return uuid vector
    fn select_all_tools(&self) -> Vec<String> {
        let mut selected_tools: Vec<String> = Vec::new();
        for id in self.id_map.keys() {
            selected_tools.push(id.clone());
        }
        selected_tools
    }

    /// get all tools info, return vector of (uuid, name, description)
    fn get_all_tools_info(&self) -> Vec<(String, String, String)> {
        self.id_map.iter().map(|(k, v)| (k.clone(), v.tool.name(), v.tool.description())).collect()
    }

    /// select tools by uuid first part, return uuid vector
    fn select_multiple_tools(&self, ids: &Vec<String>) -> Vec<String> {
        let mut selected_tools: Vec<String> = Vec::new();
        for id in ids {
            if self.id_map.contains_key(id) {
                selected_tools.push(id.clone());
            }
        }
        selected_tools
    }

    /// get approval message
    fn get_approval(&self, id: &str, args: &str, info: Option<String>, is_en: bool) -> Result<Option<String>, MyError> {
        match self.id_map.get(id) {
            Some(t) => t.tool.get_approval(args, info, is_en),
            None => Err(MyError::ToolNotExistError{id: id.to_string(), info: "BuiltInTools::get_approval()".to_string()}),
        }
    }
}
