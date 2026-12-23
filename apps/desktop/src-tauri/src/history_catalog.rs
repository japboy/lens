//! App-owned history identity and cached projection; reading never starts an Agent.
use crate::{
    app_state::AppState,
    model::{AgentKind, AppConfig},
    session_history::ProviderHistoryListing,
    session_history_store::{HistorySource, HistoryStore, ListedEntry, ScanToken},
};
use std::{path::Path, sync::Arc};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub(crate) fn install(state: &AppState, store: HistoryStore) -> Result<(), String> {
    let store = Arc::new(store);
    let writer = crate::history_writer::HistoryWriter::new(Arc::clone(&store))?;
    state
        .history_store
        .set(store)
        .map_err(|_| "History store already initialized")?;
    state
        .history_writer
        .set(writer)
        .map_err(|_| "History writer already initialized")?;
    Ok(())
}

pub(crate) fn writer(state: &AppState) -> Result<&crate::history_writer::HistoryWriter, String> {
    state
        .history_writer
        .get()
        .ok_or_else(|| "History persistence is unavailable".into())
}

pub(crate) fn store(state: &AppState) -> Result<Arc<HistoryStore>, String> {
    state.history_store.get().cloned().ok_or_else(|| {
        state
            .history_storage_error
            .get()
            .cloned()
            .unwrap_or_else(|| "History storage is unavailable".into())
    })
}

pub(crate) fn source(config: &AppConfig, agent: AgentKind) -> Result<HistorySource, String> {
    // Names and preferences do not identify the Agent's session namespace.
    let invocation = match agent {
        AgentKind::External(id) => {
            let profile = config
                .external_agents
                .iter()
                .find(|profile| profile.id == id)
                .ok_or("This Agent preset is no longer available")?;
            return HistorySource::external(profile);
        }
        AgentKind::Claude => "managed-claude-v1".into(),
        AgentKind::Codex => "managed-codex-v1".into(),
    };
    Ok(HistorySource { agent, invocation })
}

pub(crate) fn sources(config: &AppConfig) -> Result<Vec<HistorySource>, String> {
    AgentKind::MANAGED
        .into_iter()
        .chain(
            config
                .external_agents
                .iter()
                .map(|profile| AgentKind::External(profile.id)),
        )
        .map(|agent| source(config, agent))
        .collect()
}

pub(crate) fn same_source(config: &AppConfig, expected: &HistorySource) -> bool {
    source(config, expected.agent).is_ok_and(|current| current.invocation == expected.invocation)
}

pub(crate) fn apply_listing(
    store: &HistoryStore,
    token: &ScanToken,
    listing: &ProviderHistoryListing,
) -> Result<(), String> {
    let entries = listing
        .entries
        .iter()
        .map(|entry| ListedEntry {
            session_id: entry.session_id.clone(),
            title: entry.title.clone(),
            provider_updated_at: entry.updated_at.clone(),
        })
        .collect::<Vec<_>>();
    store
        .apply_listing(token, &entries, listing.complete, Some(listing.can_load))
        .map(|_| ())
}

pub(crate) fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .expect("current UTC time is representable as RFC 3339")
}

pub(crate) fn directory(cwd: &Path) -> Result<&str, String> {
    cwd.to_str()
        .ok_or_else(|| "History requires a UTF-8 working directory".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_history_namespaces_are_stable_and_distinct_from_external_antigravity() {
        let mut config = AppConfig::new("/fixture".into());
        config.external_agents[0].name = "Google Antigravity".into();
        let managed = [
            (AgentKind::Claude, "managed-claude-v1"),
            (AgentKind::Codex, "managed-codex-v1"),
        ];
        for (agent, invocation) in managed {
            assert_eq!(source(&config, agent).unwrap().invocation, invocation);
        }
        let all = sources(&config).unwrap();
        assert_eq!(
            all.len(),
            AgentKind::MANAGED.len() + config.external_agents.len()
        );
        let preset = crate::model::ExternalAgentProfile::antigravity_preset();
        let cli = HistorySource::external(&preset).unwrap();
        assert!(all.contains(&cli));
        assert_ne!(
            cli,
            HistorySource::external(&config.external_agents[0]).unwrap()
        );
    }
}
