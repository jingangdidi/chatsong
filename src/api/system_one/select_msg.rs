use tracing::{event, Level};

use super::select::{Criteria, Item, evaluate_matched};
use crate::{
    error::MyError,
    info::{
        get_previous_qa_pair,
        hide_messages_by_idx,
        restore_all_hidden_msgs,
    },
};

/// 隐藏与 `question` 无关的问答对
pub async fn hide_unrelevant_msg(uuid: &str, url: &str, question: &str) -> Result<Option<Vec<String>>, MyError> {
    restore_all_hidden_msgs(uuid);
    let previous_qa_pair = get_previous_qa_pair(uuid);
    //let items: Vec<Item> = previous_qa_pair.iter().enumerate().map(|(i, (_, qa_str))| Item::new(i.to_string(), String::new(), qa_str.clone())).collect();
    let items: Vec<Item> = previous_qa_pair // 将 Vec<问答对> 构建为 Vec<前一对+目标问答+后一对>
        .iter()
        .enumerate()
        .map(|(i, (_, qa_str))| {
            let mut description = String::new();

            if let Some((_, previous_qa)) = i.checked_sub(1).and_then(|index| previous_qa_pair.get(index)) {
                description.push_str("【前一对】\n");
                description.push_str(previous_qa);
                description.push_str("\n\n");
            }

            description.push_str("【目标问答】\n");
            description.push_str(qa_str);

            if let Some((_, next_qa)) = previous_qa_pair.get(i + 1) {
                description.push_str("\n\n【后一对】\n");
                description.push_str(next_qa);
            }

            Item::new(i.to_string(), String::new(), description)
        })
        .collect();
    let criteria = Criteria::new(
        "你是一个多轮对话历史相关性判断器。判断目标问答是否有助于理解或回答当前问题。\n\n输入包含两个字段：\n- question：当前问题。\n- description：按时间顺序拼接的历史问答，使用【前一对】、【目标问答】、【后一对】标记。缺少前一对或后一对时，对应区块可以省略。\n\n只判断【目标问答】。用相邻问答理解目标问答中的指代、省略、操作对象和承接关系。根据输入中已有的信息和明确的引用关系，按以下顺序选择标签：\n\n1. relevant\n   符合以下任一情况：\n   - 目标问答提供了当前问题可以用到的背景、事实、约束、用户偏好、方案选择、已做的尝试、失败结果、排除项或错误细节。只帮助其中一步也算相关。\n   - 相邻问答补全了目标问答的含义，且补全后的信息对当前问题有用。例如，前一对建议调整连接池上限，目标问答说“改了，还是超时”，当前问题是下一步怎么排查。目标问答提供了该调整的结果。\n   - 目标问答定义了方案、选项、步骤、约束或对象，并且当前问题或与当前问题有关的相邻问答明确引用、执行、修改或验证了这些内容。例如，目标问答给出方案一和方案二，后一对明确说“按方案一实现”，当前问题在继续该实现或排查实现结果。制定方案的目标问答判 relevant。\n\n2. possibly_relevant\n   目标问答与当前任务存在具体的潜在联系，但现有文字不足以确认指代对象、引用的是哪个方案、约束是否适用，或所提供的信息是否会被用到。例如，后一对提到“按那个方案实现”，且这项实现与当前问题有关，但结合前后问答仍无法确认“那个方案”是否指目标问答中的方案。\n\n3. not_relevant\n   结合现有语境，目标问答没有为当前任务提供有用信息，也没有与当前任务形成具体的潜在联系。相邻问答相关、使用相同词语或属于同一主题，本身不足以判定目标问答相关。".to_string(),
        &[
            ("relevant", "结合前后语境，目标问答提供了当前问题可用的信息，或定义了当前问题或相关相邻问答明确引用、执行、修改或验证的方案、步骤、约束或对象。只帮助回答其中一步也算相关。"),
            ("possibly_relevant", "目标问答与当前任务存在具体的潜在联系，但现有语境不足以确认其指代对象、引用关系、适用范围或实际用途。"),
            ("not_relevant", "结合现有语境，目标问答没有为当前任务提供有用信息，也没有与当前任务形成具体的潜在联系。"),
        ],
        &["not_relevant"],
    );
    let picked = evaluate_matched(url, question, &criteria, &items).await?;
    if picked.is_empty() {
        event!(Level::INFO, "{} all Q&A relevant, not hide any message", uuid);
        Ok(None)
    } else {
        let mut hide_ids = Vec::new();
        for p in picked {
            let idx = p.0.parse::<usize>().unwrap();
            event!(Level::INFO, "{} hide not relevant Q&A {} (prob={:.4})", uuid, idx, p.2);
            hide_messages_by_idx(uuid, &previous_qa_pair[idx].0);
            hide_ids.extend(previous_qa_pair[idx].0.iter().map(|i| i.to_string()));
        }
        Ok(Some(hide_ids))
    }
}
