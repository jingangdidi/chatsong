use crate::{parse_paras::PARAS, skills::SelectedSkills, tools::SelectedTools};
use openai_dive::v1::resources::shared::ReasoningEffort;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Settings {
    pub model: usize,
    pub tools: String,
    pub skill: String,
    pub effort: String,
    pub num: String,
    pub temp: Option<f32>,
    pub top_p: Option<f32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: PARAS.api.default,
            tools: "none".into(),
            skill: "none".into(),
            effort: "low".into(),
            num: "unlimit".into(),
            temp: None,
            top_p: None,
        }
    }
}

fn sampling(value: &str, temp: bool) -> Result<Option<f32>, String> {
    if value == "default" {
        return Ok(None);
    }
    let v = value
        .parse::<f32>()
        .map_err(|_| "采样参数需要数字或 default")?;
    if (temp && (0.0..=2.0).contains(&v)) || (!temp && v > 0.0 && v <= 1.0) {
        Ok(Some(v))
    } else {
        Err("temp 范围为 0 到 2，topp 须大于 0 且不超过 1".into())
    }
}

fn context(value: &str) -> bool {
    if value == "unlimit" {
        return true;
    }
    let n = value.strip_prefix('p').unwrap_or(value);
    let n = n.strip_suffix("qa").unwrap_or(n);
    n.parse::<usize>().is_ok_and(|n| (1..=100_000).contains(&n))
}

impl Settings {
    /// Parse into a copy. A typo must never partially update a live session.
    pub fn change(&self, input: &str, new_chat: bool) -> Result<(Self, usize), String> {
        let mut next = self.clone();
        let mut prompt = 0;
        for arg in input.split_whitespace() {
            let (key, val) = arg
                .split_once('=')
                .ok_or("参数格式为 key=value，问题前请加 --")?;
            if val.is_empty() {
                return Err("参数值不能为空".into());
            }
            match key {
                "prompt" if new_chat => prompt = val.parse().map_err(|_| "prompt 需要编号")?,
                "prompt" => return Err("prompt 只用于 !new，不会覆盖当前对话".into()),
                "model" => next.model = val.parse().map_err(|_| "model 需要编号")?,
                "tools" | "tool" => next.tools = val.into(),
                "skill" | "skills" => next.skill = val.into(),
                "effort" => next.effort = val.into(),
                "num" if context(val) => next.num = val.into(),
                "num" => return Err("num 可用 unlimit、p5qa、5qa、p10 或 10".into()),
                "temp" => next.temp = sampling(val, true)?,
                "topp" => next.top_p = sampling(val, false)?,
                _ => return Err(format!("未知参数 {key}，请用 !help 查看")),
            }
        }
        if prompt != 0 && !PARAS.prompt.contains_key(&prompt) {
            return Err("无此 Prompt，请看 !prompts".into());
        }
        if !PARAS.api.models.contains_key(&next.model) {
            return Err("无此模型，请看 !models".into());
        }
        next.selection()?;
        next.reasoning()?;
        Ok((next, prompt))
    }

    pub fn reasoning(&self) -> Result<ReasoningEffort, String> {
        use ReasoningEffort::*;
        Ok(match self.effort.as_str() {
            "minimal" => Minimal,
            "low" => Low,
            "medium" => Medium,
            "high" => High,
            "xhigh" => XHigh,
            "max" => Max,
            _ => return Err("effort 可用 minimal/low/medium/high/xhigh/max".into()),
        })
    }

    pub fn selection(&self) -> Result<(Option<SelectedTools>, Option<SelectedSkills>), String> {
        use SelectedTools as T;
        let tools = match self.tools.as_str() {
            "none" => None,
            "all" => Some(T::All),
            "builtin" => Some(T::AllBuiltIn),
            "external" => Some(T::AllExternal),
            "mcp" => Some(T::AllMcp),
            name if name.starts_with("group:") => {
                let group = Some(T::Group(name[6..].replace('_', " ")));
                if !PARAS
                    .tools
                    .get_desc_and_schema(&group)
                    .is_ok_and(|v| !v.is_empty())
                {
                    return Err("未知或空的工具组".into());
                }
                group
            }
            names => {
                let tools = PARAS.tools.get_all_tools_info();
                let mut ids = vec![];
                for name in names.split(',') {
                    let mut found = tools.iter().filter(|t| t.1 == name);
                    let entry = found
                        .next()
                        .ok_or_else(|| format!("找不到工具 {name}，请看 !tools"))?;
                    if found.next().is_some() {
                        return Err(format!("工具重名，无法选择 {name}"));
                    }
                    if !ids.contains(&entry.0) {
                        ids.push(entry.0.clone());
                    }
                }
                Some(T::Multiple(ids))
            }
        };
        let skills = match self.skill.as_str() {
            "none" => None,
            "all" => Some(SelectedSkills::All),
            s if s.starts_with("group:") => {
                let group = &s[6..];
                if !PARAS.skills.available.iter().any(|sk| sk.group == group) {
                    return Err("没有此可用技能组".into());
                }
                // Refuse a silently empty group on an unpatched Chatsong core.
                let catalog = PARAS.skills.get_group_available_skills_prompt(group.into());
                if !catalog.lines().any(|s| s.starts_with("- ")) {
                    return Err(
                        "核心未正确解析技能组。请先按 channel/README.md 修复，或选单个技能".into(),
                    );
                }
                Some(SelectedSkills::Group(group.into()))
            }
            name => {
                let mut candidates = PARAS
                    .skills
                    .available
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.meta.name == name);
                let (i, _) = candidates.next().ok_or("没有此可用技能，请看 !skills")?;
                if candidates.next().is_some() {
                    return Err("技能重名".into());
                }
                Some(SelectedSkills::Single(i))
            }
        };
        Ok((tools, skills))
    }

    pub fn summary(&self) -> String {
        let model = PARAS
            .api
            .models
            .get(&self.model)
            .map(|m| m.1.as_str())
            .unwrap_or("?");
        let value = |v: Option<f32>| v.map(|n| n.to_string()).unwrap_or_else(|| "default".into());
        format!(
            "model={} ({model})  tools={}  skill={}\neffort={}  num={}  temp={}  topp={}",
            self.model,
            self.tools,
            self.skill,
            self.effort,
            self.num,
            value(self.temp),
            value(self.top_p)
        )
    }
}

pub(super) fn catalog(kind: &str) -> String {
    let mut lines: Vec<String> = match kind {
        "models" => PARAS
            .api
            .models
            .iter()
            .map(|(i, (provider, name, _))| format!("{i}  {name} ({provider})"))
            .collect(),
        "prompts" => PARAS
            .prompt
            .iter()
            .map(|(i, p)| format!("{i}  {}", p[0]))
            .collect(),
        "tools" => PARAS
            .tools
            .get_all_tools_info()
            .into_iter()
            .map(|t| t.1)
            .collect(),
        "skills" => PARAS
            .skills
            .available
            .iter()
            .map(|s| format!("{}  [{}]", s.meta.name, s.group))
            .collect(),
        _ => Vec::new(),
    };
    lines.sort();
    if lines.is_empty() {
        "暂无可用选项".into()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_invalid_ranges() {
        for n in ["0", "p0qa", "foo", "100001", "3qaqa"] {
            assert!(!context(n));
        }
        for n in ["p3qa", "unlimit", "10", "p100"] {
            assert!(context(n));
        }
        assert!(sampling("NaN", true).is_err());
        assert!(sampling("0", false).is_err());
        assert_eq!(sampling("0", true).unwrap(), Some(0.0));
    }
}
