//! ACP 1 agents choose their own default model. Pin a configured model only
//! through the selector advertised by this agent, never by changing its mode.
use super::{APPROVAL_LIMIT, Bridge, request, string};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

fn selector(state: &Value) -> Option<&Value> {
    state["configOptions"].as_array()?.iter().find(|option| {
        option["type"] == "select"
            && (option["category"] == "model"
                || (option["category"].is_null() && option["id"] == "model"))
    })
}

fn current(state: &Value) -> Option<&str> {
    if let Some(option) = selector(state) {
        option["currentValue"].as_str()
    } else {
        // Some agents still report their current model separately. Do not
        // send unadvertised, experimental model-switch RPCs to them.
        state["models"]["currentModelId"].as_str()
    }
}

fn change<'a>(state: &'a Value, requested: &str) -> Result<Option<&'a str>> {
    if current(state) == Some(requested) {
        return Ok(None);
    }
    let option = selector(state).context("ACP 程序未提供模型选择，请移除 model 或改用程序参数")?;
    let id = string(&option["id"])?;
    let options = option["options"].as_array().context("ACP 模型列表无效")?;
    ensure!(
        options.iter().any(|entry| {
            entry["value"] == requested
                || entry["options"]
                    .as_array()
                    .is_some_and(|group| group.iter().any(|item| item["value"] == requested))
        }),
        "ACP 程序没有列出所选模型"
    );
    Ok(Some(id))
}

pub(super) fn select(
    io: &mut Bridge<'_>,
    session: &str,
    opened: &Value,
    requested: Option<&str>,
) -> Result<()> {
    if let Some(model) = requested
        && let Some(id) = change(opened, model)?
    {
        let options = request(
            io,
            3,
            "session/set_config_option",
            json!({"sessionId":session,"configId":id,"value":model}),
        )?;
        ensure!(
            selector(&options).is_some_and(|option| option["id"] == id),
            "ACP 模型选择器已变化"
        );
        return check_model(io, &options, requested);
    }
    check_model(io, opened, requested)
}

pub(super) fn check_model(
    io: &mut Bridge<'_>,
    state: &Value,
    requested: Option<&str>,
) -> Result<()> {
    if let Some(model) = requested {
        ensure!(current(state) == Some(model), "ACP 程序未确认所选模型");
        io.confirmed_model(model)?;
    } else if let Some(model) = current(state) {
        // Optional metadata. A default ID unsuitable for display should
        // neither be rendered nor prevent using the agent's default.
        let _ = io.confirmed_model(model);
    }
    Ok(())
}

pub(super) fn name(update: &Value) -> Result<&str> {
    // The programmatic name and kind are optional. The title is prose and
    // is never an identifier, preview of the inputs, or permission grant.
    for key in ["name", "kind"] {
        if !update[key].is_null() {
            return string(&update[key]);
        }
    }
    Ok("ACP")
}

#[derive(Default)]
pub(super) struct Details {
    kind: Option<String>,
    locations: Option<Value>,
    content: Option<Value>,
}

impl Details {
    pub(super) fn update(&mut self, name: &str, u: &Value, approved: bool) -> Result<()> {
        ensure!(
            u["name"].is_null() || u["name"] == name,
            "ACP 程序更改了工具名称"
        );
        if !u["kind"].is_null() {
            let kind = string(&u["kind"])?;
            ensure!(
                self.kind.as_deref().is_none_or(|k| k == kind),
                "ACP 程序更改了工具类型"
            );
            self.kind = Some(kind.to_owned());
        }
        if let Some(value) = u.get("locations") {
            ensure!(
                !approved || self.locations.as_ref() == Some(value),
                "ACP 程序更改了已审批的路径"
            );
            self.locations = Some(value.clone());
        }
        if !approved && let Some(value) = u.get("content") {
            self.content = Some(value.clone());
        }
        Ok(())
    }

    // A permission request is a patch. It may carry just the toolCallId or
    // complete a previously partial call. Never approve a title by itself.
    pub(super) fn preview(
        &mut self,
        name: &str,
        input: &mut Value,
        tool: &Value,
    ) -> Result<String> {
        self.update(name, tool, false)?;
        if let Some(asked) = tool.get("rawInput") {
            ensure!(
                input.is_null() || asked == input,
                "ACP 审批参数与当前工具不符"
            );
            *input = asked.clone();
        }
        ensure!(
            match input {
                Value::Object(map) => !map.is_empty(),
                Value::String(s) => !s.trim().is_empty(),
                Value::Array(values) => !values.is_empty(),
                _ => false,
            },
            "ACP 程序未提供工具参数，无法审批"
        );
        let mut detail = format!("参数  {input}");
        if let Some(kind) = &self.kind {
            detail.push_str(&format!("\n类型  {}", json!(kind)));
        }
        if let Some(paths) = &self.locations {
            detail.push_str(&format!("\n路径  {paths}"));
        }
        if let Some(content) = &self.content {
            detail.push_str(&format!("\n变更预览  {content}"));
        }
        ensure!(
            detail.len() <= APPROVAL_LIMIT,
            "工具请求过长，无法完整预览，已中止"
        );
        Ok(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_model_must_be_attested_or_selectable() -> Result<()> {
        let mut state = json!({"configOptions":[
            {"id":"mode","type":"select","category":"mode","currentValue":"ask"},
            {"id":"route","type":"select","category":"model","currentValue":"present",
             "options":[{"group":"other","options":[{"value":"other/model"}]}]}
        ]});
        assert_eq!(change(&state, "present")?, None);
        assert_eq!(change(&state, "other/model")?, Some("route"));
        assert!(change(&state, "ask").is_err());
        assert!(change(&state, "missing").is_err());
        assert!(change(&json!({}), "missing").is_err());
        state["configOptions"][1] =
            json!({"id":"model","type":"select","options":[{"value":"flat"}]});
        assert_eq!(change(&state, "flat")?, Some("model"));
        state["configOptions"][1]["category"] = json!("mode");
        assert!(change(&state, "flat").is_err());
        assert_eq!(
            change(&json!({"models":{"currentModelId":"present"}}), "present")?,
            None
        );
        Ok(())
    }

    #[test]
    fn an_opaque_runtime_model_is_never_rewritten_as_a_local_route() -> Result<()> {
        let model = "$runtime|openai|mcb-test(openai)";
        let mut state = json!({"configOptions":[{
            "id":"model","type":"select","currentValue":"echo","options":[{"value":model}]
        }]});
        crate::desk::agent::native::validate_acp_model(model)?;
        assert_eq!(change(&state, model)?, Some("model"));
        assert!(change(&state, "mcb-test").is_err());
        state["configOptions"][0]["currentValue"] = json!(model);
        assert_eq!(change(&state, model)?, None);
        Ok(())
    }
}
