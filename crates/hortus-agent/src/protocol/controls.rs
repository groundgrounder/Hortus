use super::*;

#[derive(Default)]
pub(crate) struct AcpControls {
    legacy_models: Vec<ModelOption>,
    legacy_current_model: Option<String>,
    model: Option<AcpOption>,
    thought_level: Option<AcpOption>,
}

struct AcpOption {
    id: Option<String>,
    current: Option<String>,
    choices: Vec<ThoughtLevelOption>,
}

#[derive(Clone, Copy)]
pub(crate) enum Control {
    Model,
    ThoughtLevel,
}

impl Control {
    pub(crate) fn stage(self) -> &'static str {
        match self {
            Self::Model => "set_model",
            Self::ThoughtLevel => "set_thought_level",
        }
    }
}

fn options(option: &Value) -> impl Iterator<Item = &Value> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|choice| match choice["options"].as_array() {
            Some(group) => group.as_slice(),
            None => std::slice::from_ref(choice),
        })
}

fn acp_option(value: &Value) -> (AcpOption, bool) {
    let has_options = value.get("options").and_then(Value::as_array).is_some();
    (
        AcpOption {
            id: string(&value["id"]),
            current: string(&value["currentValue"]),
            choices: options(value)
                .filter_map(|choice| {
                    let id = string(&choice["value"])?;
                    Some(ThoughtLevelOption {
                        name: string(&choice["name"]).unwrap_or_else(|| id.clone()),
                        description: string(&choice["description"]),
                        id,
                    })
                })
                .collect(),
        },
        has_options,
    )
}

fn apply_acp_option(slot: &mut Option<AcpOption>, incoming: AcpOption, has_options: bool) {
    if has_options {
        *slot = Some(incoming);
    } else if let Some(existing) = slot.as_mut() {
        if incoming.id.is_some() {
            existing.id = incoming.id;
        }
        if incoming.current.is_some() {
            existing.current = incoming.current;
        }
    } else {
        *slot = Some(incoming);
    }
}

impl AcpControls {
    pub(crate) fn read(&mut self, value: &Value) {
        if let Some(models) = value["models"]["availableModels"].as_array() {
            self.legacy_models = models
                .iter()
                .filter_map(|model| {
                    let id = string(&model["modelId"])?;
                    Some(ModelOption {
                        name: string(&model["name"]).unwrap_or_else(|| id.clone()),
                        description: string(&model["description"]),
                        id,
                        thought_levels: vec![],
                        default_thought_level_id: None,
                    })
                })
                .collect();
        }
        if let Some(model) =
            string(&value["models"]["currentModelId"]).or_else(|| string(&value["currentModelId"]))
        {
            self.legacy_current_model = Some(model);
        }
        if let Some(config) = value["configOptions"].as_array() {
            let incoming_model = config
                .iter()
                .find(|option| option["category"] == "model")
                .map(acp_option);
            let incoming_thought = config
                .iter()
                .find(|option| option["category"] == "thought_level")
                .map(acp_option);
            let full_model_snapshot = incoming_model
                .as_ref()
                .is_some_and(|(option, has_options)| *has_options && !option.choices.is_empty());

            if let Some((model, has_options)) = incoming_model {
                if let Some(current) = &model.current {
                    self.legacy_current_model = Some(current.clone());
                }
                apply_acp_option(&mut self.model, model, has_options);
            }
            if let Some((thought, has_options)) = incoming_thought {
                apply_acp_option(&mut self.thought_level, thought, has_options);
            } else if full_model_snapshot {
                self.thought_level = None;
            }
        }
    }

    pub(crate) fn notification(&mut self, params: &Value) -> bool {
        let update = &params["update"];
        if !matches!(
            update["sessionUpdate"].as_str(),
            Some("config_option_update" | "config_options_update")
        ) {
            return false;
        }
        self.read(update);
        true
    }

    pub(crate) fn controls(&self) -> SessionControls {
        let mut controls = SessionControls {
            models: self.legacy_models.clone(),
            current_model_id: self.legacy_current_model.clone(),
            ..SessionControls::default()
        };
        if let Some(model) = &self.model {
            if model.current.is_some() {
                controls.current_model_id.clone_from(&model.current);
            }
            if !model.choices.is_empty() {
                controls.model_config_id.clone_from(&model.id);
                controls.models = model
                    .choices
                    .iter()
                    .map(|choice| ModelOption {
                        id: choice.id.clone(),
                        name: choice.name.clone(),
                        description: choice.description.clone(),
                        thought_levels: vec![],
                        default_thought_level_id: None,
                    })
                    .collect();
            }
        }
        if let Some(level) = &self.thought_level {
            controls.current_thought_level_id.clone_from(&level.current);
            if !level.choices.is_empty() {
                controls.thought_level_config_id.clone_from(&level.id);
                controls.thought_levels.clone_from(&level.choices);
            }
        }
        controls
    }

    pub(crate) fn request(
        &self,
        control: Control,
        session: &EngineSessionId,
        value: &str,
    ) -> RuntimeResult<(&'static str, Value)> {
        let option = match control {
            Control::Model => &self.model,
            Control::ThoughtLevel => &self.thought_level,
        };
        if let Some(option) = option.as_ref().filter(|option| !option.choices.is_empty())
            && let Some(id) = &option.id
        {
            check_choice(
                option.choices.iter().map(|choice| choice.id.as_str()),
                control,
                value,
            )?;
            return Ok((
                "session/set_config_option",
                json!({"sessionId":session.0,"configId":id,"value":value}),
            ));
        }
        if matches!(control, Control::Model) {
            check_choice(
                self.legacy_models.iter().map(|model| model.id.as_str()),
                control,
                value,
            )?;
            return Ok((
                "session/set_model",
                json!({"sessionId":session.0,"modelId":value}),
            ));
        }
        Err(RuntimeError::new(
            ErrorCode::UnsupportedCapability,
            control.stage(),
        ))
    }

    pub(crate) fn set_current(&mut self, control: Control, config_id: &str, value: String) {
        let option = match control {
            Control::Model => &mut self.model,
            Control::ThoughtLevel => &mut self.thought_level,
        };
        if let Some(option) = option
            .as_mut()
            .filter(|option| option.id.as_deref() == Some(config_id))
        {
            option.current = Some(value);
        }
    }

    pub(crate) fn set_legacy_model(&mut self, value: String) {
        if let Some(option) = &mut self.model {
            option.current = None;
        }
        self.legacy_current_model = Some(value);
    }
}

pub(crate) fn check_choice<'a>(
    choices: impl Iterator<Item = &'a str>,
    control: Control,
    value: &str,
) -> RuntimeResult<()> {
    let mut choices = choices.peekable();
    if choices.peek().is_none() {
        return Err(RuntimeError::new(
            ErrorCode::UnsupportedCapability,
            control.stage(),
        ));
    }
    if choices.any(|choice| choice == value) {
        Ok(())
    } else {
        Err(RuntimeError::new(ErrorCode::InvalidInput, control.stage()))
    }
}

pub(crate) fn codex_models(result: &Value) -> Option<Vec<ModelOption>> {
    Some(
        result["data"]
            .as_array()?
            .iter()
            .filter_map(|model| {
                let id = string(&model["model"]).or_else(|| string(&model["id"]))?;
                let thought_levels = model["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|level| {
                        let id = string(&level["reasoningEffort"])?;
                        Some(ThoughtLevelOption {
                            name: id.clone(),
                            description: string(&level["description"]),
                            id,
                        })
                    })
                    .collect();
                Some(ModelOption {
                    name: string(&model["displayName"]).unwrap_or_else(|| id.clone()),
                    description: string(&model["description"]),
                    default_thought_level_id: string(&model["defaultReasoningEffort"]),
                    thought_levels,
                    id,
                })
            })
            .collect(),
    )
}

pub(crate) fn codex_thought_levels(controls: &mut SessionControls, model_changed: bool) {
    let model = controls
        .models
        .iter()
        .find(|model| Some(&model.id) == controls.current_model_id.as_ref());
    controls.thought_levels = model.map_or_else(Vec::new, |model| model.thought_levels.clone());
    let supported = |id: &str| controls.thought_levels.iter().any(|level| level.id == id);
    if controls.current_thought_level_id.is_none()
        || (model_changed
            && !controls
                .current_thought_level_id
                .as_deref()
                .is_some_and(supported))
    {
        controls.current_thought_level_id = model
            .and_then(|model| model.default_thought_level_id.as_deref())
            .filter(|id| supported(id))
            .map(str::to_owned);
    }
}
