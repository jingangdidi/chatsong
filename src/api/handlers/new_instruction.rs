use std::collections::HashMap;
use std::sync::Mutex;

use axum::extract::Query;
use super::chat_uuid::ChatUuid;
use once_cell::sync::Lazy;
use tracing::{event, Level};

pub static NEW_INSTRUCTION: Lazy<Mutex<HashMap<String, Option<String>>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// Handler for `/嵌套的前缀/instruction` GET
pub async fn instruction(Query(params): Query<HashMap<String, String>>, ChatUuid(uuid): ChatUuid) {
    if let Some(msg) = params.get("msg") {
        event!(Level::INFO, "{} user new instruction: {}", uuid, msg);
        let mut data = NEW_INSTRUCTION.lock().unwrap();
        match data.get_mut(&uuid) {
            Some(instruction) => if msg.trim().is_empty() {
                *instruction = None;
            } else {
                *instruction = Some(msg.trim().to_string());
            },
            None => if !msg.trim().is_empty() {
                data.insert(uuid, Some(msg.trim().to_string()));
            },
        }
    }
}

/// 获取指定 uuid 最新的指令
pub fn get_new_instruction(uuid: &str) -> Option<String> {
    let mut new_instruction = NEW_INSTRUCTION.lock().unwrap();
    if let Some(instruction) = new_instruction.get_mut(uuid) {
        if let Some(msg) = instruction {
            let instruction_msg = msg.clone();
            if msg != "wait" {
                *instruction = None;
            }
            return Some(instruction_msg)
        }
    }
    None
}

/// 将指定 uuid 的指令设为 None
pub fn reset_new_instruction(uuid: &str) {
    let mut new_instruction = NEW_INSTRUCTION.lock().unwrap();
    if let Some(instruction) = new_instruction.get_mut(uuid) {
        if instruction.is_some() {
            *instruction = None;
        }
    }
}
