use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Unverified,
    ToolVerified,
    UserConfirmed,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::ToolVerified => "tool_verified",
            Self::UserConfirmed => "user_confirmed",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "tool_verified" => Self::ToolVerified,
            "user_confirmed" => Self::UserConfirmed,
            _ => Self::Unverified,
        }
    }

    pub fn is_verified(self) -> bool {
        matches!(self, Self::ToolVerified | Self::UserConfirmed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemType {
    StandingRule,
    Preference,
    EpisodicNote,
    SemanticFact,
    ProceduralSkill,
}

impl ItemType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StandingRule => "standing_rule",
            Self::Preference => "preference",
            Self::EpisodicNote => "episodic_note",
            Self::SemanticFact => "semantic_fact",
            Self::ProceduralSkill => "procedural_skill",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "standing_rule" => Some(Self::StandingRule),
            "preference" => Some(Self::Preference),
            "episodic_note" => Some(Self::EpisodicNote),
            "semantic_fact" => Some(Self::SemanticFact),
            "procedural_skill" => Some(Self::ProceduralSkill),
            _ => None,
        }
    }

    pub fn is_rule_like(self) -> bool {
        matches!(self, Self::StandingRule | Self::Preference)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Active,
    Superseded,
    Contested,
    Deleted,
}

impl ItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Contested => "contested",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "superseded" => Some(Self::Superseded),
            "contested" => Some(Self::Contested),
            "deleted" => Some(Self::Deleted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    RawEvent,
    CuratedItem,
}

impl CandidateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RawEvent => "raw_event",
            Self::CuratedItem => "curated_item",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "raw_event" => Some(Self::RawEvent),
            "curated_item" => Some(Self::CuratedItem),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Mentions,
    Supersedes,
    DependsOn,
    Contradicts,
}

impl RelationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mentions => "mentions",
            Self::Supersedes => "supersedes",
            Self::DependsOn => "depends_on",
            Self::Contradicts => "contradicts",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mentions" => Some(Self::Mentions),
            "supersedes" => Some(Self::Supersedes),
            "depends_on" => Some(Self::DependsOn),
            "contradicts" => Some(Self::Contradicts),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorRole {
    #[default]
    User,
    Assistant,
    Tool,
    ToolError,
    System,
}

impl ActorRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
            Self::ToolError => "tool_error",
            Self::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "assistant" | "model" | "agent" => Self::Assistant,
            "tool" => Self::Tool,
            "tool_error" => Self::ToolError,
            "system" => Self::System,
            _ => Self::User,
        }
    }

    pub fn from_legacy_author(author: &str) -> Self {
        match author.trim().to_ascii_lowercase().as_str() {
            "assistant" | "model" | "agent" => Self::Assistant,
            "tool" => Self::Tool,
            "tool_error" => Self::ToolError,
            "system" => Self::System,
            _ => Self::User,
        }
    }
}
