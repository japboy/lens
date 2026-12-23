use crate::live_sync::ProjectionRef;
use crate::prompt_presets::PromptPresetCatalog;
pub use domain::model::{
    Bounds, ExtractionMetrics, ExtractionQuality, ExtractionResult, LensOutputBlock, NodePurpose,
    ResourceReference, SelectedWindow, SemanticRole, SourceApi, WindowIdentity,
    WindowObservableFacts,
};
use domain::prompt_template::AgentPromptTemplate;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[cfg(test)]
use crate::platform::WindowPickerReply;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Claude,
    Codex,
    External(Uuid),
}

impl AgentKind {
    pub const MANAGED: [Self; 2] = [Self::Claude, Self::Codex];

    pub fn is_external(self) -> bool {
        matches!(self, Self::External(_))
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionLayout {
    #[default]
    Compact,
    Structured,
}

impl ProjectionLayout {
    fn is_compact(&self) -> bool {
        *self == Self::Compact
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalAgentProfile {
    pub id: Uuid,
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "ProjectionLayout::is_compact")]
    pub projection_layout: ProjectionLayout,
}

impl ExternalAgentProfile {
    pub fn bundled_presets() -> Vec<Self> {
        vec![
            Self::copilot_preset(),
            Self::goose_preset(),
            Self::grok_preset(),
            Self::antigravity_preset(),
        ]
    }

    pub fn copilot_preset() -> Self {
        Self {
            projection_layout: ProjectionLayout::Compact,
            id: Uuid::from_u128(0xa14d73cb951c48eda3053829750c88da),
            name: "GitHub Copilot".into(),
            command: "copilot".into(),
            args: vec!["--acp".into(), "--stdio".into()],
        }
    }
    pub fn goose_preset() -> Self {
        Self {
            projection_layout: ProjectionLayout::Compact,
            id: Uuid::from_u128(0x6b57315e9c134e4abf4ce6bc33b10b21),
            name: "Goose".into(),
            command: "goose".into(),
            args: vec!["acp".into()],
        }
    }
    pub const ANTIGRAVITY_ID: Uuid = Uuid::from_u128(0x3a6c681c989a4132a8cd1c82025a457d);

    pub fn antigravity_preset() -> Self {
        Self {
            projection_layout: ProjectionLayout::Compact,
            id: Self::ANTIGRAVITY_ID,
            name: "Google Antigravity".into(),
            command: "agy".into(),
            args: vec!["acp".into(), "--process-per-session".into()],
        }
    }

    pub fn grok_preset() -> Self {
        Self {
            projection_layout: ProjectionLayout::Structured,
            id: Uuid::from_u128(0x09ebcfe5a77e4e6e832ff5e87f0a1310),
            name: "Grok Build".into(),
            command: "grok".into(),
            args: vec!["agent".into(), "stdio".into()],
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_nil()
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
        {
            return Err("Provide a profile ID and a name of at most 128 bytes.".into());
        }
        if self.command.as_os_str().is_empty()
            || self.command.to_string_lossy().contains('\0')
            || (!self.command.is_absolute()
                && (self.command.components().count() != 1
                    || !matches!(
                        self.command.components().next(),
                        Some(std::path::Component::Normal(_))
                    )
                    || self.command.to_string_lossy().contains('/')))
        {
            return Err(
                "Use an executable name from PATH or an absolute path, without NUL.".into(),
            );
        }
        if self.args.len() > 64
            || self.args.iter().map(String::len).sum::<usize>() > 16384
            || self.args.iter().any(|a| a.contains('\0'))
        {
            return Err("Arguments must contain no NUL, at most 64 values and 16384 bytes.".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentRuntimeStage {
    NotInstalled,
    Resolving,
    Downloading,
    Verifying,
    Installing,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentRuntimeState {
    #[serde(default)]
    pub operation_id: Option<Uuid>,
    pub stage: AgentRuntimeStage,
    #[serde(default)]
    pub agent: Option<AgentKind>,
    #[serde(default)]
    pub version: Option<String>,
    /// Last verified, confirmed managed installation, independent of an update candidate.
    #[serde(default)]
    pub current_version: Option<String>,
    #[serde(default)]
    pub downloaded_bytes: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Default for AgentRuntimeState {
    fn default() -> Self {
        Self {
            operation_id: None,
            stage: AgentRuntimeStage::NotInstalled,
            agent: None,
            version: None,
            current_version: None,
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentAuthMethodKind {
    Agent,
    Terminal,
    EnvironmentVariable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentAuthMethod {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub kind: AgentAuthMethodKind,
    pub supported: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentSelectionStage {
    Unselected,
    Checking,
    AuthenticationRequired,
    Authenticating,
    SigningOut,
    Selected,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentSelectionState {
    /// Identity of the installed runtime whose Settings catalog was discovered.
    #[serde(default)]
    pub catalog_generation: Option<Uuid>,
    /// Successful catalog publications within this generation, including model previews.
    #[serde(default)]
    pub catalog_revision: u32,
    /// Explicit model used for this catalog; absent means the Agent's default.
    #[serde(default)]
    pub catalog_model: Option<String>,
    #[serde(default)]
    pub config_options: Option<Vec<agent_client_protocol_schema::v1::SessionConfigOption>>,
    #[serde(default)]
    pub modes: Vec<agent_client_protocol_schema::v1::SessionMode>,
    #[serde(default)]
    pub agent_default: Option<String>,
    #[serde(default)]
    pub operation_id: Option<Uuid>,
    pub stage: AgentSelectionStage,
    #[serde(default)]
    pub candidate: Option<AgentKind>,
    #[serde(default)]
    pub auth_methods: Vec<AgentAuthMethod>,
    #[serde(default)]
    pub supports_logout: bool,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl AgentSelectionState {
    pub fn selected_agent(&self) -> Option<AgentKind> {
        (self.stage == AgentSelectionStage::Selected)
            .then_some(self.candidate)
            .flatten()
    }

    pub fn can_select_lens_target(&self) -> bool {
        self.selected_agent().is_some()
    }
}

impl Default for AgentSelectionState {
    fn default() -> Self {
        Self {
            operation_id: None,
            stage: AgentSelectionStage::Unselected,
            config_options: None,
            catalog_generation: None,
            catalog_revision: 0,
            catalog_model: None,
            modes: Vec::new(),
            agent_default: None,
            candidate: None,
            auth_methods: Vec::new(),
            supports_logout: false,
            message: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentRunState {
    pub run_id: Uuid,
    #[serde(default)]
    pub input_projection: Option<ProjectionRef>,
    pub kind: AgentKind,
    pub adapter_name: String,
    pub adapter_version: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub session_mode_id: Option<String>,
    #[serde(default)]
    pub auth_methods: Vec<AgentAuthMethod>,
    pub received_updates: usize,
    /// Latest bounded public Agent progress, scoped to this run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_text: Option<String>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub authentication_message: Option<String>,
}

/// An explicitly authorized HTTP MCP source. Credentials are not imported from Agents.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct McpAppServer {
    pub id: Uuid,
    pub name: String,
    pub url: String,
}

/// Immutable output identity. Resource bodies are stored outside snapshot notifications.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpAppDescriptor {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<Uuid>,
    pub operation_id: Uuid,
    pub session_id: String,
    pub server_id: String,
    pub tool_name: String,
    pub resource_uri: String,
    pub title: String,
    pub retained_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(try_from = "AppConfigWire")]
pub struct AppConfig {
    pub agent_preferences: crate::agent_preferences::AgentPreferences,
    pub agent: AgentKind,
    pub working_directory: PathBuf,
    pub external_agents: Vec<ExternalAgentProfile>,
    pub mcp_apps_servers: Vec<McpAppServer>,
    pub agent_prompt_template: AgentPromptTemplate,
    pub prompt_presets: PromptPresetCatalog,
}

impl AppConfig {
    /// Application defaults require the host to supply its resolved default directory.
    pub fn new(default_working_directory: PathBuf) -> Self {
        let prompt_presets = PromptPresetCatalog::default();
        Self {
            agent: AgentKind::Claude,
            agent_preferences: Default::default(),
            working_directory: default_working_directory,
            external_agents: ExternalAgentProfile::bundled_presets(),
            mcp_apps_servers: Vec::new(),
            agent_prompt_template: prompt_presets.selected().template.clone(),
            prompt_presets,
        }
    }

    pub fn can_add_external_agent(&self) -> bool {
        self.external_agents.len() < external_agent_capacity(&self.external_agents)
    }

    pub fn reset_external_agents(&mut self) {
        self.external_agents = ExternalAgentProfile::bundled_presets();
        self.agent_preferences
            .external
            .retain(|id, _| self.external_agents.iter().any(|profile| profile.id == *id));
        if self.agent.is_external() {
            self.agent = AgentKind::Claude;
        }
    }

    pub fn sync_prompt_template(&mut self) -> Result<(), String> {
        self.prompt_presets = self.prompt_presets.clone().normalize()?;
        self.agent_prompt_template = self.prompt_presets.selected().template.clone();
        Ok(())
    }

    pub fn projection_layout(&self) -> ProjectionLayout {
        match self.agent {
            AgentKind::External(id) => self
                .external_agents
                .iter()
                .find(|profile| profile.id == id)
                .map(|profile| profile.projection_layout)
                .unwrap_or_default(),
            AgentKind::Claude | AgentKind::Codex => ProjectionLayout::Compact,
        }
    }

    pub fn same_agent_execution(&self, other: &Self, agent: AgentKind) -> bool {
        self.agent_preferences.get(agent) == other.agent_preferences.get(agent)
            && self.same_agent_invocation(other, agent)
    }

    fn same_agent_invocation(&self, other: &Self, agent: AgentKind) -> bool {
        match agent {
            AgentKind::External(id) => {
                let left = self.external_agents.iter().find(|profile| profile.id == id);
                let right = other
                    .external_agents
                    .iter()
                    .find(|profile| profile.id == id);
                matches!((left, right), (Some(left), Some(right))
                    if left.command == right.command && left.args == right.args
                        && left.projection_layout == right.projection_layout)
            }
            _ => true,
        }
    }

    /// An admitted physical session retains its applied selectors across adapter updates.
    /// Permission policy and all other execution authority remain exact. Explicit settings
    /// saves must still close the actor before publishing changed defaults.
    pub fn same_active_session_config(&self, other: &Self) -> bool {
        self.prompt_presets.execution_revision == other.prompt_presets.execution_revision
            && self.agent == other.agent
            && self.same_agent_invocation(other, self.agent)
            && self.agent_preferences.get(self.agent).tools
                == other.agent_preferences.get(other.agent).tools
            && self.working_directory == other.working_directory
            && self.agent_prompt_template == other.agent_prompt_template
            && self.mcp_apps_servers == other.mcp_apps_servers
    }
    pub fn same_execution_config(&self, other: &Self) -> bool {
        self.prompt_presets.execution_revision == other.prompt_presets.execution_revision
            && self.agent == other.agent
            && self.same_agent_execution(other, self.agent)
            && self.working_directory == other.working_directory
            && self.agent_prompt_template == other.agent_prompt_template
            && self.mcp_apps_servers == other.mcp_apps_servers
    }

    pub fn settings_require_antigravity_migration(bytes: &[u8]) -> Result<bool, serde_json::Error> {
        Ok(serde_json::from_slice::<AppConfigWire>(bytes)?.requires_antigravity_migration())
    }

    pub fn settings_require_prompt_migration(bytes: &[u8]) -> Result<bool, serde_json::Error> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        Ok(current_catalog_needs_selection(&value["prompt_presets"])
            || catalog_has_legacy_ids(&value["prompt_presets"]))
    }

    /// Persisted settings may omit fields. Their host-dependent default is explicit.
    pub fn decode_settings(
        bytes: &[u8],
        default_working_directory: PathBuf,
    ) -> Result<Self, serde_json::Error> {
        let mut wire: AppConfigWire = serde_json::from_slice(bytes)?;
        wire.migrate_managed_antigravity()
            .map_err(serde::de::Error::custom)?;
        wire.into_config(default_working_directory)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedAgent {
    Antigravity,
    #[serde(untagged)]
    Current(AgentKind),
}

#[derive(Default, Deserialize)]
struct SavedPreferences {
    antigravity: Option<crate::agent_preferences::AgentDefaults>,
    #[serde(flatten)]
    current: crate::agent_preferences::AgentPreferences,
}

#[derive(Deserialize)]
#[serde(default)]
struct AppConfigWire {
    agent_preferences: SavedPreferences,
    agent: SavedAgent,
    #[serde(deserialize_with = "present_directory")]
    working_directory: Option<PathBuf>,
    #[serde(deserialize_with = "present_external_agents")]
    external_agents: Option<Vec<ExternalAgentProfile>>,
    mcp_apps_servers: Vec<McpAppServer>,
    #[serde(deserialize_with = "present_prompt_presets")]
    prompt_presets: Option<PromptPresetCatalog>,
}

fn present_external_agents<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<ExternalAgentProfile>>, D::Error> {
    Vec::<ExternalAgentProfile>::deserialize(deserializer).map(Some)
}

fn catalog_has_legacy_ids(value: &serde_json::Value) -> bool {
    value["schema_version"] == 2
        && value["presets"].as_array().is_some_and(|presets| {
            presets.iter().any(|p| {
                crate::prompt_presets::LEGACY_PRESET_IDS
                    .iter()
                    .any(|(old, _)| p["id"].as_str() == Some(*old))
            })
        })
}

fn current_catalog_needs_selection(value: &serde_json::Value) -> bool {
    value["schema_version"] == 2
        && value
            .get("presets")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|presets| {
                !presets.is_empty()
                    && (value.get("selected_id").is_none()
                        || value["selected_id"].as_str().is_some_and(|selected| {
                            !presets
                                .iter()
                                .any(|preset| preset["id"].as_str() == Some(selected))
                        }))
            })
}

fn present_prompt_presets<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PromptPresetCatalog>, D::Error> {
    let mut value = serde_json::Value::deserialize(deserializer)?;
    if current_catalog_needs_selection(&value) {
        value["selected_id"] = value["presets"][0]["id"].clone();
    }
    match value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
    {
        Some(1) => Err(serde::de::Error::custom(
            "Legacy prompt catalog requires recovery; saved content cannot be replaced automatically.",
        )),
        Some(2) => serde_json::from_value::<PromptPresetCatalog>(value)
            .map(|catalog| Some(catalog.migrate_legacy_ids()))
            .map_err(serde::de::Error::custom),
        _ => Err(serde::de::Error::custom(
            "unsupported prompt preset catalog schema",
        )),
    }
}

// A missing setting can use the supplied host default; an explicit null was never a path.
fn present_directory<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PathBuf>, D::Error> {
    PathBuf::deserialize(deserializer).map(Some)
}

impl Default for AppConfigWire {
    fn default() -> Self {
        Self {
            agent: SavedAgent::Current(AgentKind::Claude),
            agent_preferences: Default::default(),
            working_directory: None,
            external_agents: None,
            mcp_apps_servers: Vec::new(),
            prompt_presets: None,
        }
    }
}

// Reserve a slot for the former built-in even when all 16 profile slots were occupied.
fn external_agent_capacity(profiles: &[ExternalAgentProfile]) -> usize {
    16 + usize::from(
        profiles
            .iter()
            .any(|p| p.id == ExternalAgentProfile::ANTIGRAVITY_ID),
    )
}

impl AppConfigWire {
    fn requires_antigravity_migration(&self) -> bool {
        matches!(self.agent, SavedAgent::Antigravity)
            || self.agent_preferences.antigravity.is_some()
    }

    fn migrate_managed_antigravity(&mut self) -> Result<(), String> {
        if !self.requires_antigravity_migration() {
            return Ok(());
        }

        let preset = ExternalAgentProfile::antigravity_preset();
        let id = preset.id;
        let profiles = self.external_agents.get_or_insert_default();
        if let Some(existing) = profiles.iter().find(|p| p.id == id) {
            if existing != &preset {
                return Err("The Antigravity preset ID is already used by another profile.".into());
            }
        } else {
            profiles.push(preset);
        }
        if let Some(defaults) = self.agent_preferences.antigravity.take() {
            self.agent_preferences
                .current
                .external
                .entry(id)
                .or_insert(defaults);
        }
        if matches!(self.agent, SavedAgent::Antigravity) {
            self.agent = SavedAgent::Current(AgentKind::External(id));
        }
        Ok(())
    }

    fn into_config(self, default_working_directory: PathBuf) -> Result<AppConfig, String> {
        let SavedAgent::Current(agent) = self.agent else {
            return Err("Use the external Google Antigravity preset.".into());
        };
        let agent_preferences = self.agent_preferences.current;
        if self.agent_preferences.antigravity.is_some() {
            return Err("Use the external Google Antigravity preset.".into());
        }
        let external_agents = self.external_agents.unwrap_or_default();
        if external_agents.len() > external_agent_capacity(&external_agents) {
            return Err(
                "At most 16 external Agent profiles plus Google Antigravity are supported.".into(),
            );
        }
        let mut ids = std::collections::HashSet::new();
        for profile in &external_agents {
            profile.validate()?;
            if !ids.insert(profile.id) {
                return Err("External Agent profile IDs must be unique.".into());
            }
        }
        if let AgentKind::External(id) = agent {
            if !ids.contains(&id) {
                return Err("Selected external Agent profile does not exist.".into());
            }
        }
        if agent_preferences
            .external
            .keys()
            .any(|id| !ids.contains(id))
        {
            return Err("External Agent defaults reference an unknown profile.".into());
        }
        let prompt_presets = self.prompt_presets.ok_or(
            "Saved settings have no prompt catalog. Restore or explicitly recreate the catalog.",
        )?.normalize()?;
        Ok(AppConfig {
            agent,
            external_agents,
            mcp_apps_servers: self.mcp_apps_servers,
            agent_preferences,
            working_directory: self.working_directory.unwrap_or(default_working_directory),
            agent_prompt_template: prompt_presets.selected().template.clone(),
            prompt_presets,
        })
    }
}

impl TryFrom<AppConfigWire> for AppConfig {
    type Error = String;

    fn try_from(wire: AppConfigWire) -> Result<Self, Self::Error> {
        // A current snapshot carries its directory. Legacy persisted input uses decode_settings,
        // where its host fallback is explicit instead of an ambient deserialization side effect.
        let directory = wire
            .working_directory
            .clone()
            .ok_or("missing field `working_directory`")?;
        wire.into_config(directory)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LensStage {
    Idle,
    Selecting,
    Extracting,
    Ready,
    Connecting,
    AuthenticationRequired,
    Transforming,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LensMonitoringLifecycle {
    Watching,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LensSourceHealth {
    Healthy,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LensFreshness {
    None,
    Current,
    Checking,
    Stale,
    Unverified,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LensRefreshOutcome {
    Unchanged,
    Updated,
    Failed,
}

pub const LIVE_AGENT_REFRESH_INTERVAL_SECONDS: u64 = 3 * 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LensLiveState {
    pub lifecycle: LensMonitoringLifecycle,
    pub health: LensSourceHealth,
    pub freshness: LensFreshness,
    pub agent_refresh_interval_seconds: u64,
    #[serde(default)]
    pub last_outcome: Option<LensRefreshOutcome>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LensRepresentation {
    #[serde(default = "initial_prompt_execution_revision")]
    pub prompt_execution_revision: u32,
    pub representation_id: Uuid,
    pub context_id: Uuid,
    pub context_revision: u64,
    pub projection: ProjectionRef,
    #[serde(default)]
    pub delivery: Option<domain::projection::LensDelivery>,
    pub run_id: Uuid,
    pub output_blocks: std::sync::Arc<Vec<LensOutputBlock>>,
    #[serde(default)]
    pub mcp_apps: Vec<McpAppDescriptor>,
}

impl LensRepresentation {
    /// Current means current for the declared delivered coverage, not omitted pixels.
    pub fn is_current_for(
        &self,
        source: &ProjectionRef,
        delivery: Option<&domain::projection::LensDelivery>,
        prompt_revision: u32,
    ) -> bool {
        if self.prompt_execution_revision != prompt_revision {
            return false;
        }
        match (self.delivery.as_ref(), delivery) {
            (Some(previous), Some(latest)) => {
                previous.source_projection == self.projection
                    && &latest.source_projection == source
                    && previous.projection.digest == latest.projection.digest
                    && previous.coverage == latest.coverage
                    && latest.coverage.mode != domain::projection::LensDeliveryMode::Unavailable
            }
            // Persisted representations predating delivery provenance retain their
            // original exact-source comparison only while both sides lack it.
            (None, None) => &self.projection == source,
            (Some(_), None) | (None, Some(_)) => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LensPendingRepresentation {
    pub turn_id: Uuid,
    pub target_projection: ProjectionRef,
    #[serde(default)]
    pub base_representation_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LensTargetSelectionStage {
    Picking,
    Reviewing,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LensTargetSelectionItem {
    pub id: String,
    pub window: SelectedWindow,
    #[serde(default)]
    pub preview_uri: Option<String>,
    #[serde(default)]
    pub preview_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LensTargetSelection {
    pub selection_id: Uuid,
    pub stage: LensTargetSelectionStage,
    pub maximum_targets: usize,
    #[serde(default)]
    pub anchor: Option<Bounds>,
    #[serde(default)]
    pub items: Vec<LensTargetSelectionItem>,
    #[serde(default)]
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LensState {
    #[serde(default = "initial_prompt_execution_revision")]
    pub prompt_execution_revision: u32,
    #[serde(default)]
    pub session_controls: Option<crate::session_controls::AgentSessionControlState>,
    #[serde(default)]
    pub operation_id: Option<Uuid>,
    pub stage: LensStage,
    #[serde(default)]
    pub selection: Option<LensTargetSelection>,
    #[serde(default)]
    pub target_set: Option<domain::lens::LensTargetSet>,
    #[serde(default)]
    pub context: Option<std::sync::Arc<domain::lens::LensContext>>,
    #[serde(default)]
    pub input: Option<std::sync::Arc<domain::lens::LensInput>>,
    #[serde(default)]
    pub projection: Option<ProjectionRef>,
    #[serde(default)]
    pub delivery: Option<domain::projection::LensDelivery>,
    #[serde(default)]
    pub output_blocks: std::sync::Arc<Vec<LensOutputBlock>>,
    #[serde(default)]
    pub mcp_apps: Vec<McpAppDescriptor>,
    #[serde(default)]
    pub representation: Option<LensRepresentation>,
    #[serde(default)]
    pub response_history: crate::response_history::LensResponseHistory,
    #[serde(default)]
    pub pending_representation: Option<LensPendingRepresentation>,
    #[serde(default)]
    pub live: Option<LensLiveState>,
    #[serde(default)]
    pub agent: Option<AgentRunState>,
    #[serde(default)]
    pub error: Option<String>,
}

fn initial_prompt_execution_revision() -> u32 {
    1
}

impl Default for LensState {
    fn default() -> Self {
        Self {
            prompt_execution_revision: initial_prompt_execution_revision(),
            operation_id: None,
            stage: LensStage::Idle,
            session_controls: None,
            selection: None,
            target_set: None,
            context: None,
            input: None,
            projection: None,
            delivery: None,
            output_blocks: Vec::new().into(),
            mcp_apps: Vec::new(),
            representation: None,
            response_history: Default::default(),
            pending_representation: None,
            live: None,
            agent: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppSnapshot {
    pub revision: u32,
    pub config: AppConfig,
    pub agent_runtime: AgentRuntimeState,
    pub agent_selection: AgentSelectionState,
    pub lens: LensState,
}

impl AppSnapshot {
    pub fn new(config: AppConfig) -> Self {
        Self {
            revision: 0,
            config,
            agent_runtime: AgentRuntimeState::default(),
            agent_selection: AgentSelectionState::default(),
            lens: LensState::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn representation_currentness_requires_matching_delivery_and_retains_legacy_exact_source() {
        use domain::projection::{
            LensDelivery, LensDeliveryCoverage, LensDeliveryMode, LensSourceDelivery,
        };
        let projection = |revision, digit: char| {
            ProjectionRef::new(
                std::num::NonZeroU64::new(revision).unwrap(),
                serde_json::from_str(&format!("\"{}\"", digit.to_string().repeat(64))).unwrap(),
            )
        };
        let source = projection(1, 'a');
        let newer_source = projection(2, 'b');
        let delivered = projection(1, 'c');
        let complete = LensDeliveryCoverage {
            projection_has_loss: Some(false),
            mode: LensDeliveryMode::Complete,
            sources: vec![LensSourceDelivery {
                source_id: "source-0".into(),
                mode: LensDeliveryMode::Complete,
                omitted_media: Vec::new(),
            }],
        };
        let previous = LensDelivery {
            source_projection: source.clone(),
            projection: delivered.clone(),
            coverage: complete,
        };
        let mut representation = LensRepresentation {
            prompt_execution_revision: 1,
            representation_id: Uuid::from_u128(1),
            context_id: Uuid::from_u128(2),
            context_revision: 1,
            projection: source.clone(),
            delivery: Some(previous.clone()),
            run_id: Uuid::from_u128(3),
            output_blocks: Default::default(),
            mcp_apps: Vec::new(),
        };
        assert!(representation.is_current_for(&source, Some(&previous), 1));
        assert!(!representation.is_current_for(&source, Some(&previous), 2));

        let mut latest = previous.clone();
        latest.projection = projection(1, 'd');
        assert!(!representation.is_current_for(&source, Some(&latest), 1));
        latest = previous.clone();
        latest.coverage.mode = LensDeliveryMode::Unavailable;
        latest.coverage.sources[0].mode = LensDeliveryMode::Unavailable;
        assert!(!representation.is_current_for(&source, Some(&latest), 1));
        latest = previous.clone();
        latest.coverage.sources[0].source_id = "source-1".into();
        assert!(!representation.is_current_for(&source, Some(&latest), 1));

        latest = previous.clone();
        latest.source_projection = newer_source.clone();
        latest.projection = projection(2, 'c');
        assert!(representation.is_current_for(&newer_source, Some(&latest), 1));
        assert!(!representation.is_current_for(&source, Some(&latest), 1));
        assert!(!representation.is_current_for(&source, None, 1));

        representation.delivery = None;
        assert!(representation.is_current_for(&source, None, 1));
        assert!(!representation.is_current_for(&newer_source, None, 1));
        assert!(!representation.is_current_for(&source, Some(&previous), 1));
    }

    #[test]
    fn existing_settings_without_recoverable_prompts_do_not_receive_defaults() {
        for value in [
            serde_json::json!({}),
            serde_json::json!({"response_prompt":"old literal {text}"}),
            serde_json::json!({"prompt_presets":{"schema_version":1,"presets":[{"description":"old"}]}}),
            serde_json::json!({"prompt_presets":{"schema_version":2,"revision":1,"execution_revision":1,"selected_id":"gone","presets":[]}}),
        ] {
            let bytes = serde_json::to_vec(&value).unwrap();
            assert!(!AppConfig::settings_require_prompt_migration(&bytes).unwrap());
            assert!(AppConfig::decode_settings(&bytes, PathBuf::from("/host")).is_err());
        }
        let mut config = AppConfig::new(PathBuf::from("/host"));
        config.prompt_presets.presets[0].name = "My visual".into();
        let bytes = serde_json::to_vec(&config).unwrap();
        assert!(!AppConfig::settings_require_prompt_migration(&bytes).unwrap());
        assert_eq!(
            AppConfig::decode_settings(&bytes, PathBuf::from("/other")).unwrap(),
            config
        );
    }

    #[test]
    fn selection_repair_preserves_every_saved_record_and_revision() {
        let mut original = AppConfig::new("/fixture".into());
        original.prompt_presets.presets.truncate(2);
        original.prompt_presets.presets[0].name = "Saved custom title".into();
        original.prompt_presets.presets[0]
            .template
            .common
            .push_str("\nRetain this instruction.");
        original.prompt_presets.revision = 9;
        original.prompt_presets.execution_revision = 4;
        original.sync_prompt_template().unwrap();
        for missing in [true, false] {
            let mut saved = serde_json::to_value(&original).unwrap();
            if missing {
                saved["prompt_presets"]
                    .as_object_mut()
                    .unwrap()
                    .remove("selected_id");
            } else {
                saved["prompt_presets"]["selected_id"] = "removed".into();
            }
            let bytes = serde_json::to_vec(&saved).unwrap();
            assert!(AppConfig::settings_require_prompt_migration(&bytes).unwrap());
            let repaired = AppConfig::decode_settings(&bytes, "/other".into()).unwrap();
            assert_eq!(repaired, original);
            assert!(!AppConfig::settings_require_prompt_migration(
                &serde_json::to_vec(&repaired).unwrap()
            )
            .unwrap());
        }
    }

    #[test]
    fn legacy_ids_migrate_without_changing_content_and_are_idempotent() {
        for selected in ["conceptual", "practical", "analytical"] {
            let expected = AppConfig::new(PathBuf::from("/host"));
            let mut expected = expected;
            expected.prompt_presets.selected_id = selected.into();
            expected.prompt_presets.presets[0].name = "My edited preset".into();
            expected.prompt_presets.presets[0]
                .template
                .common
                .push_str("\nKeep my instructions.");
            expected.sync_prompt_template().unwrap();
            let mut old = serde_json::to_value(&expected).unwrap();
            for (legacy, current) in crate::prompt_presets::LEGACY_PRESET_IDS {
                for preset in old["prompt_presets"]["presets"].as_array_mut().unwrap() {
                    if preset["id"] == current {
                        preset["id"] = legacy.into();
                        preset["bundled_source"]["id"] = legacy.into();
                    }
                }
                if old["prompt_presets"]["selected_id"] == current {
                    old["prompt_presets"]["selected_id"] = legacy.into();
                }
            }
            let bytes = serde_json::to_vec(&old).unwrap();
            assert!(AppConfig::settings_require_prompt_migration(&bytes).unwrap());
            let actual = AppConfig::decode_settings(&bytes, PathBuf::from("/other")).unwrap();
            assert_eq!(actual, expected);
            let saved = serde_json::to_vec(&actual).unwrap();
            assert!(!AppConfig::settings_require_prompt_migration(&saved).unwrap());
            assert_eq!(
                AppConfig::decode_settings(&saved, PathBuf::from("/other")).unwrap(),
                actual
            );
        }
    }

    #[test]
    fn legacy_id_collision_preserves_both_records_and_selected_content() {
        let mut value = serde_json::to_value(AppConfig::new(PathBuf::from("/host"))).unwrap();
        let mut legacy = value["prompt_presets"]["presets"][0].clone();
        legacy["id"] = "conceptual-learner".into();
        legacy["bundled_source"]["id"] = "conceptual-learner".into();
        legacy["name"] = "Legacy customization".into();
        value["prompt_presets"]["presets"]
            .as_array_mut()
            .unwrap()
            .push(legacy);
        value["prompt_presets"]["selected_id"] = "conceptual-learner".into();
        let config = AppConfig::decode_settings(
            &serde_json::to_vec(&value).unwrap(),
            PathBuf::from("/host"),
        )
        .unwrap();
        assert_eq!(config.prompt_presets.presets.len(), 6);
        assert_eq!(config.prompt_presets.selected_id, "conceptual-migrated-1");
        assert_eq!(
            config.prompt_presets.selected().name,
            "Legacy customization"
        );
        assert_eq!(config.prompt_presets.selected().bundled_source, None);
        assert_eq!(config.prompt_presets.presets[0].id, "conceptual");
    }

    #[test]
    fn older_bundle_contents_are_preserved_until_an_explicit_reset() {
        for version in [1, 2, 3, 4, 5, 6, 7, 8, 9] {
            let mut config = AppConfig::new(PathBuf::from("/host"));
            config
                .prompt_presets
                .presets
                .retain(|preset| preset.id != "illustrated");
            if version < 6 {
                config
                    .prompt_presets
                    .presets
                    .retain(|preset| preset.id != "evocative");
            }
            if version < 4 {
                let mut retired = config.prompt_presets.presets[0].clone();
                retired.id = "visual-learner".into();
                retired.bundled_source.as_mut().unwrap().id = retired.id.clone();
                config.prompt_presets.selected_id = retired.id.clone();
                config.prompt_presets.presets.insert(0, retired);
            }
            if version == 1 {
                config.prompt_presets.presets.truncate(3);
            }
            let names: &[&str] = if version >= 6 {
                &["Conceptual", "Practical", "Analytical", "Evocative"]
            } else if version >= 4 {
                &["Conceptual", "Practical", "Analytical"]
            } else {
                &[
                    "Visual Learner",
                    "Conceptual Learner",
                    "Practical Learner",
                    "Analytical Learner",
                ]
            };
            for (preset, &name) in config.prompt_presets.presets.iter_mut().zip(names) {
                preset.name = if version >= 3 {
                    if name == "Visual Learner" {
                        "Infographic".into()
                    } else {
                        name.trim_end_matches(" Learner").into()
                    }
                } else {
                    name.into()
                };
                preset.bundled_source.as_mut().unwrap().version = version;
                preset.template.common =
                    "{turn_instruction}\nPreviously saved instructions.".into();
            }
            config.sync_prompt_template().unwrap();
            let bytes = serde_json::to_vec(&config).unwrap();
            assert!(!AppConfig::settings_require_prompt_migration(&bytes).unwrap());
            let loaded = AppConfig::decode_settings(&bytes, PathBuf::from("/other")).unwrap();
            assert_eq!(loaded, config);
            let reset = loaded
                .prompt_presets
                .apply(crate::prompt_presets::PromptPresetMutation::ResetAll {
                    expected_catalog_revision: loaded.prompt_presets.revision,
                })
                .unwrap();
            assert_eq!(reset.presets.len(), 5);
            assert_eq!(reset.selected_id, "conceptual");
            assert!(!reset
                .presets
                .iter()
                .any(|preset| preset.id == "visual-learner"));
            for (actual, seed) in reset
                .presets
                .iter()
                .zip(crate::prompt_presets::bundled_presets())
            {
                assert_eq!(actual.name, seed.name);
                assert_eq!(actual.template, seed.template);
                assert_eq!(actual.bundled_source, seed.bundled_source);
            }
        }
    }

    #[test]
    fn settings_reject_invalid_current_catalog_and_nonprompt_fields() {
        for value in [
            serde_json::json!({"working_directory":null}),
            serde_json::json!({"agent":"unknown"}),
            serde_json::json!({"prompt_presets":null}),
            serde_json::json!({"prompt_presets":{"schema_version":3}}),
            serde_json::json!({"prompt_presets":{"schema_version":2}}),
            serde_json::json!({"prompt_presets":{"schema_version":2,"revision":0,"execution_revision":1,"presets":[]}}),
            serde_json::json!({"prompt_presets":{"schema_version":2,"revision":1,"execution_revision":1,"presets":null}}),
        ] {
            assert!(AppConfig::decode_settings(
                &serde_json::to_vec(&value).unwrap(),
                PathBuf::from("/host")
            )
            .is_err());
        }
        assert!(serde_json::from_str::<AppConfig>("{}").is_err());
        let snapshot = AppSnapshot::new(AppConfig::new(PathBuf::from("/snapshot")));
        let decoded: AppSnapshot =
            serde_json::from_slice(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
        assert_eq!(decoded, snapshot);
    }

    #[test]
    fn picker_reply_preserves_every_serialized_window() {
        let reply: WindowPickerReply = serde_json::from_str(
            r#"{
                "status":"selected",
                "windows":[
                    {"window_id":9,"title":"Nine","application_name":"App Z","bundle_id":"z.example","pid":90,"frame":{"x":0.0,"y":0.0,"width":900.0,"height":700.0}},
                    {"window_id":7,"title":"Seven","application_name":"App A","bundle_id":"a.example","pid":70,"frame":{"x":10.0,"y":20.0,"width":800.0,"height":600.0}}
                ]
            }"#,
        )
        .expect("valid native multi-window reply");
        let windows = reply
            .into_selected()
            .expect("selected reply")
            .expect("selected windows");

        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].identity.window_id, 9);
        assert_eq!(windows[1].identity.window_id, 7);
    }

    #[test]
    fn only_an_authenticated_selection_enables_lens_target_selection() {
        for stage in [
            AgentSelectionStage::Unselected,
            AgentSelectionStage::Checking,
            AgentSelectionStage::AuthenticationRequired,
            AgentSelectionStage::Authenticating,
            AgentSelectionStage::SigningOut,
            AgentSelectionStage::Failed,
        ] {
            let state = AgentSelectionState {
                stage,
                candidate: Some(AgentKind::Codex),
                ..AgentSelectionState::default()
            };
            assert_eq!(state.selected_agent(), None);
            assert!(!state.can_select_lens_target());
        }

        let selected = AgentSelectionState {
            stage: AgentSelectionStage::Selected,
            candidate: Some(AgentKind::Codex),
            ..AgentSelectionState::default()
        };
        assert_eq!(selected.selected_agent(), Some(AgentKind::Codex));
        assert!(selected.can_select_lens_target());
    }
    #[test]
    fn active_session_retains_choices_but_not_changed_execution_or_permission_authority() {
        use crate::agent_preferences::{SavedChoice, ToolPolicy};
        let mut original = AppConfig::new("/fixture".into());
        original.agent = AgentKind::Codex;
        original.agent_preferences.codex.choices = vec![SavedChoice {
            config_id: "model".into(),
            value: "retired-model".into(),
        }];
        let mut normalized = original.clone();
        normalized.agent_preferences.codex.choices.clear();
        assert!(original.same_active_session_config(&normalized));
        assert!(!original.same_execution_config(&normalized));
        for axis in 0..5 {
            let mut changed = normalized.clone();
            match axis {
                0 => changed.agent_preferences.codex.tools.execute = ToolPolicy::Allow,
                1 => changed.working_directory = "/other".into(),
                2 => changed.agent = AgentKind::Claude,
                3 => changed.prompt_presets.execution_revision += 1,
                4 => changed.agent_prompt_template.common.push_str("changed"),
                _ => unreachable!(),
            }
            assert!(
                !original.same_active_session_config(&changed),
                "axis {axis}"
            );
        }
        let profile = original.external_agents[0].clone();
        original.agent = AgentKind::External(profile.id);
        let mut changed = original.clone();
        changed.external_agents[0].command = "/changed/agent".into();
        assert!(!original.same_active_session_config(&changed));
        changed = original.clone();
        changed.external_agents[0].args.push("--changed".into());
        assert!(!original.same_active_session_config(&changed));
    }

    #[test]
    fn projection_layout_defaults_and_wire_are_connection_owned() {
        let mut config = AppConfig::new("/fixture".into());
        for agent in AgentKind::MANAGED {
            config.agent = agent;
            assert_eq!(config.projection_layout(), ProjectionLayout::Compact);
        }
        for profile in config.external_agents.clone() {
            config.agent = AgentKind::External(profile.id);
            let expected = if profile.id == ExternalAgentProfile::grok_preset().id {
                ProjectionLayout::Structured
            } else {
                ProjectionLayout::Compact
            };
            assert_eq!(config.projection_layout(), expected);
            let wire = serde_json::to_value(&profile).unwrap();
            assert_eq!(
                wire.get("projection_layout").is_some(),
                expected == ProjectionLayout::Structured
            );
            assert_eq!(
                serde_json::from_value::<ExternalAgentProfile>(wire.clone()).unwrap(),
                profile
            );
            let mut explicit = wire;
            explicit["projection_layout"] = serde_json::json!("compact");
            let compact = serde_json::from_value::<ExternalAgentProfile>(explicit.clone()).unwrap();
            assert_eq!(compact.projection_layout, ProjectionLayout::Compact);
            assert!(serde_json::to_value(compact)
                .unwrap()
                .get("projection_layout")
                .is_none());
            explicit["projection_layout"] = serde_json::json!("automatic");
            assert!(serde_json::from_value::<ExternalAgentProfile>(explicit).is_err());
        }
        config.agent = AgentKind::External(ExternalAgentProfile::grok_preset().id);
        let mut legacy = serde_json::to_value(&config).unwrap();
        for profile in legacy["external_agents"].as_array_mut().unwrap() {
            profile.as_object_mut().unwrap().remove("projection_layout");
        }
        let decoded =
            AppConfig::decode_settings(&serde_json::to_vec(&legacy).unwrap(), "/fixture".into())
                .unwrap();
        assert_eq!(decoded.projection_layout(), ProjectionLayout::Compact);
        assert_eq!(serde_json::to_value(&decoded).unwrap(), legacy);
        let mut reset = decoded;
        reset.reset_external_agents();
        reset.agent = config.agent;
        assert_eq!(reset.projection_layout(), ProjectionLayout::Structured);
    }

    #[test]
    fn projection_layout_changes_execution_identity_without_name_inference() {
        let mut config = AppConfig::new("/fixture".into());
        let grok = ExternalAgentProfile::grok_preset();
        config.agent = AgentKind::External(grok.id);
        let mut changed = config.clone();
        let profile = changed
            .external_agents
            .iter_mut()
            .find(|p| p.id == grok.id)
            .unwrap();
        profile.name = "Renamed unrelated Agent".into();
        assert!(config.same_execution_config(&changed));
        assert!(config.same_active_session_config(&changed));
        assert_eq!(changed.projection_layout(), ProjectionLayout::Structured);
        changed
            .external_agents
            .iter_mut()
            .find(|p| p.id == grok.id)
            .unwrap()
            .projection_layout = ProjectionLayout::Compact;
        assert!(!config.same_agent_execution(&changed, config.agent));
        assert!(!config.same_execution_config(&changed));
        assert!(!config.same_active_session_config(&changed));
        assert_eq!(changed.projection_layout(), ProjectionLayout::Compact);
    }

    #[test]
    fn external_executable_is_part_of_execution_identity_and_legacy_defaults() {
        let mut config = AppConfig::new("/fixture".into());
        config.external_agents.clear();
        let previous = config.clone();
        config.external_agents.push(ExternalAgentProfile {
            projection_layout: Default::default(),
            id: Uuid::from_u128(1),
            name: "Custom".into(),
            command: "/user/agent".into(),
            args: vec![],
        });
        assert!(!config
            .same_agent_execution(&previous, AgentKind::External(config.external_agents[0].id)));
        let mut saved = serde_json::to_value(AppConfig::new("/fixture".into())).unwrap();
        saved.as_object_mut().unwrap().remove("external_agents");
        let decoded =
            AppConfig::decode_settings(&serde_json::to_vec(&saved).unwrap(), "/fixture".into())
                .unwrap();
        assert!(decoded.external_agents.is_empty());
        assert!(decoded.agent_preferences.external.is_empty());
    }
    #[test]
    fn external_profiles_preserve_managed_wire_and_reject_invalid_catalogs() {
        assert_eq!(serde_json::to_value(AgentKind::Claude).unwrap(), "claude");
        assert_eq!(serde_json::to_value(AgentKind::Codex).unwrap(), "codex");
        assert!(serde_json::from_str::<AgentKind>(r#""antigravity""#).is_err());
        let id = Uuid::from_u128(1);
        let profile = ExternalAgentProfile {
            projection_layout: Default::default(),
            id,
            name: "Custom".into(),
            command: std::path::absolute("test-agent").unwrap(),
            args: vec!["".into(), "argument with spaces".into()],
        };
        assert!(profile.command.is_absolute());
        let mut config = AppConfig::new("/fixture".into());
        config.external_agents = vec![profile.clone()];
        config.agent = AgentKind::External(id);
        let wire = serde_json::to_value(&config).unwrap();
        assert_eq!(wire["agent"]["external"], id.to_string());
        assert_eq!(
            AppConfig::decode_settings(&serde_json::to_vec(&wire).unwrap(), "/fixture".into())
                .unwrap(),
            config
        );
        for profiles in [vec![profile.clone(); 2], vec![profile.clone(); 17], vec![]] {
            let mut invalid = wire.clone();
            invalid["external_agents"] = serde_json::to_value(profiles).unwrap();
            assert!(AppConfig::decode_settings(
                &serde_json::to_vec(&invalid).unwrap(),
                "/fixture".into()
            )
            .is_err());
        }
        let mut renamed = config.clone();
        renamed.external_agents[0].name = "Renamed".into();
        assert!(config.same_execution_config(&renamed));
        renamed.external_agents[0].args.push("--changed".into());
        assert!(!config.same_execution_config(&renamed));
    }

    #[test]
    fn migrates_antigravity_selection_and_preferences_once() {
        let preset = ExternalAgentProfile::antigravity_preset();
        assert_eq!(
            preset.id.to_string(),
            "3a6c681c-989a-4132-a8cd-1c82025a457d"
        );
        assert_eq!(preset.command, PathBuf::from("agy"));
        assert_eq!(preset.args, ["acp", "--process-per-session"]);
        let mut initial = AppConfig::new("/fixture".into());
        initial.external_agents.retain(|p| p.id != preset.id);
        let mut saved = serde_json::to_value(&initial).unwrap();
        saved["agent"] = "antigravity".into();
        let decode = |wire: &serde_json::Value| {
            AppConfig::decode_settings(&serde_json::to_vec(wire).unwrap(), "/fixture".into())
                .unwrap()
        };
        assert!(serde_json::from_value::<AppConfig>(saved.clone()).is_err());
        let selected = AgentKind::External(preset.id);
        assert_eq!(decode(&saved).agent, selected);
        saved["agent_preferences"]["antigravity"] = serde_json::json!({
            "choices": [{"config_id": "model", "value": "gemini-model"}],
            "tools": {"execute": "allow"}
        });
        assert!(AppConfig::settings_require_antigravity_migration(
            &serde_json::to_vec(&saved).unwrap()
        )
        .unwrap());
        let mut migrated = decode(&saved);
        assert_eq!(migrated.agent, selected);
        assert_eq!(migrated.external_agents.last(), Some(&preset));
        assert_eq!(
            migrated.agent_preferences.get(selected).choices[0].value,
            "gemini-model"
        );
        let current = serde_json::to_value(&migrated).unwrap();
        assert!(current["agent_preferences"].get("antigravity").is_none());
        assert_eq!(
            current["agent_preferences"]["external"][preset.id.to_string()]["tools"]["execute"],
            "allow"
        );
        assert!(!AppConfig::settings_require_antigravity_migration(
            &serde_json::to_vec(&current).unwrap()
        )
        .unwrap());
        assert_eq!(decode(&current), migrated);
        migrated.agent = AgentKind::Claude;
        migrated.external_agents.retain(|p| p.id != preset.id);
        migrated.agent_preferences.external.remove(&preset.id);
        assert_eq!(decode(&serde_json::to_value(migrated).unwrap()), initial);
    }

    #[test]
    fn migration_preserves_all_sixteen_existing_profiles_and_their_selection() {
        let mut config = AppConfig::new("/fixture".into());
        config.external_agents = (1..=16)
            .map(|n| ExternalAgentProfile {
                id: Uuid::from_u128(n),
                ..ExternalAgentProfile::copilot_preset()
            })
            .collect();
        config.agent = AgentKind::External(config.external_agents[0].id);
        assert!(!config.can_add_external_agent());
        let mut saved = serde_json::to_value(&config).unwrap();
        saved["agent_preferences"]["antigravity"] = serde_json::json!({});
        let migrated =
            AppConfig::decode_settings(&serde_json::to_vec(&saved).unwrap(), "/fixture".into())
                .unwrap();
        assert_eq!(migrated.agent, config.agent);
        assert_eq!(migrated.external_agents[..16], config.external_agents);
        assert_eq!(migrated.external_agents.len(), 17);
        assert!(!migrated.can_add_external_agent());
        assert_eq!(
            serde_json::from_value::<AppConfig>(serde_json::to_value(&migrated).unwrap()).unwrap(),
            migrated
        );
        config
            .external_agents
            .push(ExternalAgentProfile::goose_preset());
        assert!(
            serde_json::from_value::<AppConfig>(serde_json::to_value(config).unwrap()).is_err()
        );
    }
    #[test]
    fn initial_external_profiles_have_stable_distinct_ids_and_literal_commands() {
        let goose = ExternalAgentProfile::goose_preset();
        let copilot = ExternalAgentProfile::copilot_preset();
        assert_eq!(goose.id.to_string(), "6b57315e-9c13-4e4a-bf4c-e6bc33b10b21");
        assert_eq!(
            copilot.id.to_string(),
            "a14d73cb-951c-48ed-a305-3829750c88da"
        );
        assert_ne!(goose.id, copilot.id);
        assert_eq!(copilot.name, "GitHub Copilot");
        assert_eq!(copilot.command, PathBuf::from("copilot"));
        assert_eq!(copilot.args, ["--acp", "--stdio"]);
        let grok = ExternalAgentProfile::grok_preset();
        assert_eq!(grok.id.to_string(), "09ebcfe5-a77e-4e6e-832f-f5e87f0a1310");
        assert_ne!(grok.id, goose.id);
        assert_ne!(grok.id, copilot.id);
        assert_eq!(grok.name, "Grok Build");
        assert_eq!(grok.command, PathBuf::from("grok"));
        assert_eq!(grok.args, ["agent", "stdio"]);
        for profile in [goose, copilot, grok] {
            profile.validate().unwrap();
        }
    }

    #[test]
    fn saved_external_profiles_are_never_augmented_with_initial_presets() {
        let initial = AppConfig::new("/fixture".into());
        let mut customized = ExternalAgentProfile::copilot_preset();
        customized.name = "My connection".into();
        customized.command = std::path::absolute("custom-test-agent").unwrap();
        assert!(customized.command.is_absolute());
        customized.args = vec!["custom-acp".into()];
        for profiles in [
            vec![
                ExternalAgentProfile::goose_preset(),
                ExternalAgentProfile::copilot_preset(),
            ],
            vec![ExternalAgentProfile::goose_preset()],
            vec![ExternalAgentProfile::copilot_preset()],
            vec![customized],
            vec![],
        ] {
            let mut saved = initial.clone();
            saved.external_agents = profiles;
            let loaded =
                AppConfig::decode_settings(&serde_json::to_vec(&saved).unwrap(), "/other".into())
                    .unwrap();
            assert_eq!(loaded, saved);
        }
    }

    #[test]
    fn explicit_external_reset_restores_the_declared_preset_order() {
        let mut config = AppConfig::new("/fixture".into());
        config.external_agents.reverse();
        config.reset_external_agents();
        assert_eq!(
            config.external_agents,
            vec![
                ExternalAgentProfile::copilot_preset(),
                ExternalAgentProfile::goose_preset(),
                ExternalAgentProfile::grok_preset(),
                ExternalAgentProfile::antigravity_preset(),
            ]
        );
    }

    #[test]
    fn only_new_settings_seed_external_profiles_and_legacy_markers_are_inert() {
        let initial = AppConfig::new("/fixture".into());
        assert_eq!(
            initial.external_agents,
            vec![
                ExternalAgentProfile::copilot_preset(),
                ExternalAgentProfile::goose_preset(),
                ExternalAgentProfile::grok_preset(),
                ExternalAgentProfile::antigravity_preset(),
            ]
        );
        for marker in [None, Some(0), Some(1), Some(99)] {
            for missing in [true, false] {
                let mut saved = serde_json::to_value(&initial).unwrap();
                if missing {
                    saved.as_object_mut().unwrap().remove("external_agents");
                } else {
                    saved["external_agents"] = serde_json::json!([]);
                }
                if let Some(version) = marker {
                    saved["external_agent_presets_version"] = version.into();
                }
                let loaded = AppConfig::decode_settings(
                    &serde_json::to_vec(&saved).unwrap(),
                    "/other".into(),
                )
                .unwrap();
                assert!(loaded.external_agents.is_empty());
                assert_eq!(loaded.prompt_presets, initial.prompt_presets);
                let saved_again = serde_json::to_value(&loaded).unwrap();
                assert!(saved_again.get("external_agent_presets_version").is_none());
                assert!(AppConfig::decode_settings(
                    &serde_json::to_vec(&saved_again).unwrap(),
                    "/other".into()
                )
                .unwrap()
                .external_agents
                .is_empty());
            }
        }
    }
}
