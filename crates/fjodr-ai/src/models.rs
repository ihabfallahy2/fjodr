use fjodr_proto::{Agent, Choice, Tier};

/// Three models for one agent, or one fixed model from the old configuration form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSet {
    pub light: String,
    pub standard: String,
    pub strong: String,
    /// When set, this name is used for every turn and the bar cannot cycle.
    pub fixed: Option<String>,
}

impl ModelSet {
    pub fn claude_defaults() -> Self {
        Self {
            light: "haiku".into(),
            standard: "sonnet".into(),
            strong: "opus".into(),
            fixed: None,
        }
    }

    pub fn codex_defaults() -> Self {
        Self {
            light: "gpt-6-luna".into(),
            standard: "gpt-6.1-terra".into(),
            strong: "gpt-6.3-astra".into(),
            fixed: None,
        }
    }

    pub fn for_agent(agent: Agent) -> Self {
        match agent {
            Agent::Claude => Self::claude_defaults(),
            Agent::Codex => Self::codex_defaults(),
        }
    }

    pub fn name(&self, tier: Tier) -> &str {
        if let Some(fixed) = &self.fixed {
            return fixed;
        }
        match tier {
            Tier::Light => &self.light,
            Tier::Standard => &self.standard,
            Tier::Strong => &self.strong,
        }
    }

    pub fn is_fixed(&self) -> bool {
        self.fixed.is_some()
    }
}

impl Default for ModelSet {
    fn default() -> Self {
        Self::claude_defaults()
    }
}

/// Short label shown beside the agent name, for example `Haiku`.
pub fn display_name(model: &str) -> String {
    let raw = model.rsplit(['/', ':']).next().unwrap_or(model);
    let token = raw
        .rsplit('-')
        .find(|part| {
            matches!(
                part.to_ascii_lowercase().as_str(),
                "haiku" | "sonnet" | "opus" | "luna" | "terra" | "astra"
            )
        })
        .unwrap_or(raw);
    let mut chars = token.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub fn choice_tier(choice: Choice) -> Option<Tier> {
    match choice {
        Choice::Light => Some(Tier::Light),
        Choice::Standard => Some(Tier::Standard),
        Choice::Strong => Some(Tier::Strong),
        Choice::Auto | Choice::Fixed => None,
    }
}

pub fn next_choice(choice: Choice) -> Choice {
    match choice {
        Choice::Auto => Choice::Light,
        Choice::Light => Choice::Standard,
        Choice::Standard => Choice::Strong,
        Choice::Strong | Choice::Fixed => Choice::Auto,
    }
}

pub fn effort_for(tier: Tier) -> &'static str {
    match tier {
        Tier::Light => "low",
        Tier::Standard | Tier::Strong => "medium",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_uses_the_family_name() {
        assert_eq!(display_name("haiku"), "Haiku");
        assert_eq!(display_name("claude-sonnet-5-5"), "Sonnet");
        assert_eq!(display_name("gpt-6.1-terra"), "Terra");
        assert_eq!(display_name("custom-model"), "Custom-model");
    }
}
