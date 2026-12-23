//! External ACP profile integration boundaries; live model use is explicitly opt-in.
use super::*;

fn external_id() -> Uuid {
    Uuid::from_u128(1)
}
fn external() -> AgentKind {
    AgentKind::External(external_id())
}
fn profile(command: PathBuf) -> crate::model::ExternalAgentProfile {
    crate::model::ExternalAgentProfile {
        projection_layout: Default::default(),
        id: external_id(),
        name: "Personal ACP connection".into(),
        command,
        args: vec!["acp".into()],
    }
}

struct TestTray;
impl crate::ui::TrayOutput<tauri::test::MockRuntime> for TestTray {
    fn apply(
        &self,
        _: &tauri::AppHandle<tauri::test::MockRuntime>,
        _: crate::ui::TrayMenuPresentation,
    ) -> Result<(), String> {
        Ok(())
    }
}

fn app(state: AppState) -> tauri::App<tauri::test::MockRuntime> {
    crate::configure_shell(
        tauri::test::mock_builder().manage(state),
        crate::platform::Presentation(Arc::new(crate::test_support::UnusedPresentation)),
        crate::ui::TrayPresentation(Arc::new(TestTray)),
        AgentServices(Arc::new(DefaultAgentHost)),
    )
    .build(crate::product_context())
    .unwrap()
}

#[tokio::test]
#[ignore = "Explicit opt-in: sends one synthetic prompt through the installed Goose provider and production HTML publisher"]
async fn installed_goose_persistent_actor_publishes_synthetic_html() {
    installed_external_persistent_actor_publishes_synthetic_html(SyntheticAgent::Goose).await;
}

#[tokio::test]
#[ignore = "Explicit opt-in: sends one synthetic prompt through installed Copilot and the production HTML publisher"]
// Account-shell environment resolution intentionally does not preserve arbitrary
// test-runner environment overrides. For isolated CLI state, pass a disposable
// executable wrapper that sets COPILOT_HOME and execs the installed Copilot.
async fn installed_copilot_persistent_actor_publishes_synthetic_html() {
    installed_external_persistent_actor_publishes_synthetic_html(SyntheticAgent::Copilot).await;
}

#[tokio::test]
#[ignore = "Explicit opt-in: sends synthetic text and unsupported-image fallback through installed Grok and production HTML publisher"]
async fn installed_grok_persistent_actor_publishes_text_fallback_html() {
    installed_external_persistent_actor_publishes_synthetic_html(SyntheticAgent::Grok).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyntheticAgent {
    Goose,
    Copilot,
    Grok,
}

async fn installed_external_persistent_actor_publishes_synthetic_html(agent: SyntheticAgent) {
    use crate::model::LensOutputBlock;
    use usecase::agent_preferences::{SavedChoice, ToolPolicies, ToolPolicy};

    let helper = crate::agent_environment::test_helper_executable()
        .expect("set LENS_TEST_AGENT_HELPER_EXECUTABLE to the built Lens binary for production self-exec helpers");
    assert!(
        helper.is_file(),
        "the explicit Lens helper executable must exist"
    );
    let executable = std::env::var_os(match agent {
        SyntheticAgent::Grok => "LENS_GROK_EXECUTABLE",
        SyntheticAgent::Copilot => "LENS_COPILOT_EXECUTABLE",
        SyntheticAgent::Goose => "LENS_GOOSE_EXECUTABLE",
    })
    .expect("set the explicitly requested installed Agent executable");
    struct TemporaryDirectory(PathBuf);
    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let directory = TemporaryDirectory(
        std::env::temp_dir().join(format!("lens-external-synthetic-turn-{}", Uuid::new_v4())),
    );
    std::fs::create_dir_all(&directory.0).unwrap();
    let mut state = crate::test_support::state();
    state.store = crate::store::ConfigStore::at_path(directory.0.join("lens-settings.json"));
    let operation_id = Uuid::new_v4();
    let (input, media) = if agent == SyntheticAgent::Grok {
        let (input, media) = tests::sample_input_with_media(
            "Synthetic fixture: text fallback works. \u{65e5}\u{672c}\u{8a9e}\u{306e}\u{30c6}\u{30ad}\u{30b9}\u{30c8}\u{3067}\u{3059}\u{3002}",
        );
        (input, vec![media])
    } else {
        (
            tests::sample_input("Synthetic test fixture: Lens external publisher works."),
            vec![],
        )
    };
    let (projection, projection_ref) = tests::sample_projection(&input, &media);
    {
        let mut snapshot = state.runtime.write().unwrap();
        snapshot.config.agent = external();
        let connection = match agent {
            SyntheticAgent::Grok => {
                let mut connection = crate::model::ExternalAgentProfile::grok_preset();
                connection.id = external_id();
                connection.command = executable.into();
                assert_eq!(connection.projection_layout, ProjectionLayout::Structured);
                connection
            }
            SyntheticAgent::Copilot => {
                let mut connection = profile(executable.into());
                connection.args = vec!["--acp".into(), "--stdio".into()];
                connection
            }
            SyntheticAgent::Goose => profile(executable.into()),
        };
        snapshot.config.external_agents = vec![connection];
        snapshot.config.working_directory = directory.0.clone();
        snapshot
            .config
            .agent_preferences
            .external
            .entry(external_id())
            .or_default()
            .choices = if agent != SyntheticAgent::Goose {
            vec![]
        } else {
            vec![SavedChoice {
                config_id: "mode".into(),
                value: "approve".into(),
            }]
        };
        snapshot
            .config
            .agent_preferences
            .external
            .entry(external_id())
            .or_default()
            .tools = ToolPolicies {
            read: ToolPolicy::Deny,
            search: ToolPolicy::Deny,
            fetch: ToolPolicy::Deny,
            other: ToolPolicy::Allow,
            ..ToolPolicies::default()
        };
        snapshot.config.agent_prompt_template = AgentPromptTemplate {
            common: "This is a synthetic integration test. {turn_instruction} Use only the Lens HTML publication tool, exactly once, with the current turn_id supplied in the publication metadata. Publish a tiny complete static HTML document containing the exact text LENS_EXTERNAL_SYNTHETIC_OK. Do not use filesystem, shell, network retrieval, extension-management, or other tools. Do not inspect any files or settings. Do not include scripts or external resources. After successful publication, reply Done and end the turn.".into(),
            full_projection: "The attached observation is synthetic test data.".into(),
            ..AgentPromptTemplate::default()
        };
        snapshot.config.agent_prompt_template.validate().unwrap();
        snapshot.agent_selection = AgentSelectionState {
            candidate: Some(external()),
            stage: AgentSelectionStage::Selected,
            ..Default::default()
        };
        snapshot.lens = LensState {
            operation_id: Some(operation_id),
            stage: LensStage::Ready,
            context: Some(tests::sample_context(1).into()),
            input: Some(input.into()),
            projection: Some(projection_ref.clone()),
            ..Default::default()
        };
    }
    let config = state.config().unwrap();
    state.store.save(&config).unwrap();
    let app = app(state);
    let mailbox = Arc::new(AgentSessionMailbox::new());
    let (turn, completion) = AgentSessionTurn::new(1, projection_ref.clone(), projection);
    mailbox.replace(turn).unwrap();
    let (shutdown, shutdown_receiver) = watch::channel(false);
    let actor = run_persistent_session_actor(
        app.handle().clone(),
        Uuid::new_v4(),
        AgentSessionIdentity {
            operation_id,
            context_id: Uuid::nil(),
            effective_working_directory: crate::store::effective_working_directory(&config),
            config,
        },
        mailbox,
        shutdown_receiver,
    );
    tokio::pin!(actor);
    let mut actor_finished = false;
    let result = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(120), completion) => {
            result.map_err(|_| "synthetic external turn timed out".to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
                .and_then(|result| result)
        }
        _ = &mut actor => {
            actor_finished = true;
            Err("external actor stopped before turn completion".into())
        }
    };
    // Shut down and reap the persistent connection before any assertion can panic.
    let _ = shutdown.send(true);
    if !actor_finished {
        tokio::time::timeout(Duration::from_secs(10), &mut actor)
            .await
            .expect("external actor must stop after shutdown");
    }
    let lens = app.state::<AppState>().lens().unwrap();
    if result.is_err() {
        eprintln!(
            "synthetic startup failure: stage={:?}, error_present={}",
            lens.stage,
            lens.error.is_some()
        );
    }
    result.expect("synthetic external turn must complete");
    // Emit only fixed diagnostic labels and counts, never Agent text, arguments,
    // credentials, paths, transport headers, or URLs.
    let controls = lens.session_controls.as_ref();
    let blocks = lens
        .representation
        .as_ref()
        .map(|value| value.output_blocks.as_slice())
        .unwrap_or(&lens.output_blocks);
    let markdown = blocks
        .iter()
        .filter_map(|block| match block {
            LensOutputBlock::Markdown { text, .. } => Some(text.to_lowercase()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    eprintln!(
        "synthetic external Agent diagnostics: {}",
        serde_json::json!({
            "stage": lens.stage,
            "stop_reason": lens.agent.as_ref().and_then(|agent| agent.stop_reason.as_deref()).map(|reason| match reason { "end_turn" => "end_turn", "cancelled" => "cancelled", "max_tokens" => "max_tokens", _ => "other" }),
            "updates": lens.agent.as_ref().map(|agent| agent.received_updates),
            "html_blocks": blocks.iter().filter(|block| matches!(block, LensOutputBlock::Html { .. })).count(),
            "markdown_characters": markdown.chars().count(),
            "response_mentions": (["done", "publish", "permission", "denied", "cancel", "error", "failed", "cannot", "unable", "lens_external_synthetic_ok"].into_iter().filter(|word| markdown.contains(word)).collect::<Vec<_>>()),
            "approve_effective": controls.is_some_and(|state| state.effective_mode.as_deref() == Some("approve")),
            "permission_correlation_rejected": controls.and_then(|state| state.notice.as_deref()).is_some_and(|notice| notice.starts_with("Tool permission denied")),
            "control_notice_present": controls.is_some_and(|state| state.notice.is_some()),
            "interaction_statuses": controls.map(|state| state.interactions.iter().map(|interaction| interaction.status).collect::<Vec<_>>()),
        })
    );
    assert_eq!(lens.stage, LensStage::Completed, "{:?}", lens.error);
    let representation = lens.representation.expect("committed representation");
    assert_eq!(representation.projection, projection_ref);
    if agent == SyntheticAgent::Grok {
        let delivery = representation
            .delivery
            .as_ref()
            .expect("submitted delivery provenance");
        assert_eq!(
            delivery.coverage.mode,
            crate::live_sync::LensDeliveryMode::TextOnlyPartial
        );
        assert_ne!(
            delivery.projection.digest,
            delivery.source_projection.digest
        );
        assert_eq!(delivery.coverage.sources[0].omitted_media.len(), 1);
    }
    let html = representation
        .output_blocks
        .iter()
        .filter_map(|block| {
            if let LensOutputBlock::Html {
                text, byte_length, ..
            } = block
            {
                assert_eq!(*byte_length, text.len());
                Some(text)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(html.len(), 1, "one production publisher artifact");
    assert!(html[0].contains("LENS_EXTERNAL_SYNTHETIC_OK"));
    let controls = lens.session_controls.expect("session controls snapshot");
    assert!(!controls.active, "actor shutdown closes its controls");
}

#[test]
fn changed_executable_or_execution_config_cannot_complete_an_old_probe() {
    let state = crate::test_support::state();
    let operation = Uuid::new_v4();
    {
        let mut snapshot = state.runtime.write().unwrap();
        snapshot.config.agent = AgentKind::Codex;
        snapshot.config.external_agents = vec![profile("/old/agent".into())];
        snapshot.agent_selection = AgentSelectionState {
            operation_id: Some(operation),
            candidate: Some(external()),
            stage: AgentSelectionStage::Checking,
            ..Default::default()
        };
    }
    let expected = state.config().unwrap();
    let app = app(state);
    let state = app.state::<AppState>();
    state.runtime.write().unwrap().config.external_agents[0].command = "/new/agent".into();
    assert!(!complete_agent_selection(app.handle(), operation, external(), &expected).unwrap());
    assert_eq!(
        state.agent_selection().unwrap().stage,
        AgentSelectionStage::Failed
    );
    state.runtime.write().unwrap().config = expected.clone();
    state.runtime.write().unwrap().config.external_agents[0]
        .args
        .push("--new-profile".into());
    assert!(!complete_agent_selection(app.handle(), operation, external(), &expected).unwrap());
    state.runtime.write().unwrap().config = expected.clone();
    state.runtime.write().unwrap().config.external_agents[0].id = Uuid::new_v4();
    assert!(!complete_agent_selection(app.handle(), operation, external(), &expected).unwrap());
    state.runtime.write().unwrap().config = expected.clone();
    state.runtime.write().unwrap().config.working_directory = "/new/directory".into();
    assert!(!complete_agent_selection(app.handle(), operation, external(), &expected).unwrap());
    state.runtime.write().unwrap().config = expected.clone();
    state.runtime.write().unwrap().agent_selection.operation_id = Some(Uuid::new_v4());
    assert!(!complete_agent_selection(app.handle(), operation, external(), &expected).unwrap());
}

#[tokio::test]
async fn unsupported_logout_does_not_invalidate_external_readiness() {
    let state = crate::test_support::state();
    state.runtime.write().unwrap().agent_selection = AgentSelectionState {
        candidate: Some(external()),
        stage: AgentSelectionStage::Selected,
        supports_logout: false,
        ..Default::default()
    };
    let app = app(state);
    assert!(sign_out_selection(app.handle().clone()).await.is_err());
    assert_eq!(
        app.state::<AppState>().agent_selection().unwrap().stage,
        AgentSelectionStage::Selected
    );
}

#[tokio::test]
async fn missing_external_profile_never_installs_a_managed_runtime() {
    let app = app(crate::test_support::state());
    assert!(agent_runtime::resolve_installed(app.handle(), external())
        .await
        .unwrap()
        .is_none());
    assert!(agent_runtime::resolve(app.handle(), external())
        .await
        .unwrap_err()
        .contains("External ACP command"));
    assert!(agent_runtime::resolve_for_session(app.handle(), external())
        .await
        .unwrap_err()
        .contains("External ACP command"));
}

#[tokio::test]
#[ignore = "Explicit opt-in: uses the installed Goose configuration to create an empty ACP session, without model prompts"]
async fn installed_goose_resolver_and_readiness_session() {
    let path = std::env::var_os("LENS_GOOSE_EXECUTABLE")
        .expect("set LENS_GOOSE_EXECUTABLE to an absolute Goose CLI path");
    let selected = verify_cli_session(profile(path.into()), &["acp"]).await;
    assert!(!selected.supports_logout);
}

#[tokio::test]
#[ignore = "Explicit opt-in: creates an empty ACP session using the installed Antigravity CLI"]
async fn installed_antigravity_resolver_and_readiness_session() {
    let mut preset = crate::model::ExternalAgentProfile::antigravity_preset();
    if let Some(path) = std::env::var_os("LENS_ANTIGRAVITY_EXECUTABLE") {
        preset.command = path.into();
    }
    verify_cli_session(preset, &["acp", "--process-per-session"]).await;
}

async fn verify_cli_session(
    preset: crate::model::ExternalAgentProfile,
    args: &[&str],
) -> AgentSelectionState {
    let state = crate::test_support::state();
    let directory = tempfile::tempdir().unwrap();
    let agent = AgentKind::External(preset.id);
    {
        let mut snapshot = state.runtime.write().unwrap();
        snapshot.config.external_agents = vec![preset];
        snapshot.config.agent = agent;
        snapshot.config.working_directory = directory.path().to_owned();
    }
    let app = app(state);
    let selected = select_agent(app.handle().clone(), agent).await.unwrap();
    assert_eq!(
        selected.stage,
        AgentSelectionStage::Selected,
        "{:?}",
        selected.error
    );
    let runtime = agent_runtime::resolve_installed(app.handle(), agent)
        .await
        .unwrap()
        .unwrap();
    assert!(runtime.installation.is_none());
    assert_eq!(runtime.args, args);
    selected
}

#[tokio::test]
async fn saved_external_profile_survives_failed_acp_verification_without_ready_state() {
    use std::os::unix::fs::PermissionsExt;
    let directory = std::env::temp_dir().join(format!("lens-save-external-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let executable = directory.join("custom executable");
    std::fs::write(&executable, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let state = crate::test_support::state();
    {
        let mut snapshot = state.runtime.write().unwrap();
        snapshot.config.agent = external();
        snapshot.config.external_agents = vec![profile(executable.clone())];
        snapshot.agent_selection = AgentSelectionState {
            candidate: Some(external()),
            stage: AgentSelectionStage::Selected,
            ..Default::default()
        };
    }
    let app = app(state);
    let mut saved = profile(executable);
    saved.args = vec!["--stdio".into(), "literal space".into()];
    let selection = crate::commands::save_external_agent(
        app.handle().clone(),
        crate::external_agent::ExternalAgentDraft {
            id: saved.id,
            name: saved.name.clone(),
            command: saved.command.to_str().unwrap().into(),
            arguments: shlex::try_join(saved.args.iter().map(String::as_str)).unwrap(),
        },
    )
    .await
    .unwrap();
    assert_eq!(selection.stage, AgentSelectionStage::Failed);
    assert!(!selection.can_select_lens_target());
    assert_eq!(
        app.state::<AppState>().config().unwrap().external_agents,
        vec![saved.clone()]
    );
    assert_eq!(
        app.state::<AppState>().store.load().external_agents,
        vec![saved]
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn deleting_unrelated_profile_preserves_selection_and_selected_delete_is_unverified() {
    let mut state = crate::test_support::state();
    let directory = std::env::temp_dir().join(format!("lens-profile-delete-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let executable = directory.join("user-owned-agent");
    std::fs::write(&executable, "user owned").unwrap();
    state.store = crate::store::ConfigStore::at_path(directory.join("settings.json"));
    let second_id = Uuid::from_u128(2);
    {
        let mut snapshot = state.runtime.write().unwrap();
        snapshot.lens.delivery = Some(crate::test_support::delivery());
        let mut second = profile(executable.clone());
        second.id = second_id;
        snapshot.config.external_agents = vec![profile(executable.clone()), second];
        snapshot.config.agent = external();
        snapshot.agent_selection = AgentSelectionState {
            candidate: Some(external()),
            stage: AgentSelectionStage::Selected,
            ..Default::default()
        };
    }
    let application = app(state);
    crate::commands::delete_external_agent(application.handle().clone(), second_id).unwrap();
    assert!(application
        .state::<AppState>()
        .lens()
        .unwrap()
        .delivery
        .is_some());
    assert_eq!(
        application
            .state::<AppState>()
            .snapshot()
            .unwrap()
            .agent_selection
            .selected_agent(),
        Some(external())
    );
    let result =
        crate::commands::delete_external_agent(application.handle().clone(), external_id())
            .unwrap();
    assert_eq!(result.agent, AgentKind::Claude);
    assert!(application
        .state::<AppState>()
        .lens()
        .unwrap()
        .delivery
        .is_none());
    assert!(application
        .state::<AppState>()
        .snapshot()
        .unwrap()
        .agent_selection
        .selected_agent()
        .is_none());
    assert!(executable.exists());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn completing_agent_selection_clears_previous_agent_delivery_only_on_change() {
    for same_agent in [false, true] {
        let state = crate::test_support::state();
        let operation = Uuid::new_v4();
        {
            let mut snapshot = state.runtime.write().unwrap();
            snapshot.config.agent = if same_agent {
                external()
            } else {
                AgentKind::Codex
            };
            snapshot.config.external_agents = vec![profile("/usr/bin/true".into())];
            snapshot.agent_selection = AgentSelectionState {
                operation_id: Some(operation),
                candidate: Some(external()),
                stage: AgentSelectionStage::Checking,
                ..Default::default()
            };
            snapshot.lens.delivery = Some(crate::test_support::delivery());
        }
        let expected = state.config().unwrap();
        let application = app(state);
        assert!(
            complete_agent_selection(application.handle(), operation, external(), &expected)
                .unwrap()
        );
        assert_eq!(
            application
                .state::<AppState>()
                .lens()
                .unwrap()
                .delivery
                .is_some(),
            same_agent
        );
    }
}
