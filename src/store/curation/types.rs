use serde::{Deserialize, Serialize};

use crate::core::domain::{ItemStatus, ItemType, MemoryEvent, MemoryItem};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewListMode {
    #[default]
    Review,
    Unverified,
    Contested,
    Active,
    All,
}

impl ReviewListMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "review" | "pending" => Some(Self::Review),
            "unverified" => Some(Self::Unverified),
            "contested" | "conflicts" => Some(Self::Contested),
            "active" => Some(Self::Active),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReviewFilter {
    pub mode: ReviewListMode,
    pub item_type: Option<ItemType>,
    pub author_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemInspection {
    pub item: MemoryItem,
    pub source_events: Vec<MemoryEvent>,
    pub conflicting_items: Vec<MemoryItem>,
    pub supersedes_item: Option<MemoryItem>,
    pub superseded_by: Vec<MemoryItem>,
    pub entities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RejectOutcome {
    pub item_id: String,
    pub purged: bool,
    pub status: ItemStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictResolutionReport {
    pub winner: MemoryItem,
    pub superseded_ids: Vec<String>,
}
