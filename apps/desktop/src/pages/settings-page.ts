import { parseSettingsDestination } from "ui/presentation/agent-prompt-template";
import { snapshotStatus } from "ui/presentation/snapshot-status";
import { PageAttachment } from "../rendering/page-attachment";
import { ReactiveElement } from "lit";
import { customElement, state } from "lit/decorators.js";
import { AppSnapshotController } from "../application/app-snapshot-controller";
import { CommandController } from "../application/command-controller";
import { HistoryController } from "../application/history-controller";
import type { CommandIdentity } from "../application/command-state";
import { settingsFeedback, settingsViewModel } from "../application/view-models";
import { tauriWebviewPort } from "../application/webview-port";
import { platformFromSearch } from "../presentation-context";
import { LensSettingsView } from "ui/components/views/lens-settings-view";
import type { SettingsIntent } from "ui/contracts/events";
import { AccessibilityPermissionController } from "../application/accessibility-permission-controller";
import { agentLabel, selectedAgent } from "ui/presentation/view-model";
import type { LensAgentSettings } from "ui/components/settings/lens-agent-settings";

@customElement("lens-settings-page")
export class SettingsPage extends ReactiveElement {
  private readonly port = tauriWebviewPort;
  private readonly snapshots = new AppSnapshotController(this, this.port);
  private readonly commands = new CommandController(this);
  private readonly history = new HistoryController(this, {
    listHistory: (offset, limit) => this.port.listHistory(offset, limit),
    openHistory: (id, revision) => this.port.openHistory(id, revision),
    deleteHistory: (id, revision) => this.port.deleteHistory(id, revision),
    deleteAllHistory: (revision) => this.port.deleteAllHistory(revision),
    syncHistory: () => this.port.syncHistory(),
    confirmAction: (message, title) => this.port.confirmAction(message, title),
  });
  private readonly platform = platformFromSearch(window.location.search);
  @state() private aboutOpenError = "";
  @state() private mcpToolCatalogs: import("ui/contracts/lens").McpServerToolCatalog[] = [];
  private mcpCatalogKey = "";
  private mcpCatalogGeneration = 0;
  private readonly accessibility = new AccessibilityPermissionController(this, this.port);

  private readonly attachment = new PageAttachment(
    this,
    () => this.view,
    () => {
      this.view.activate();
    },
    [
      {
        name: "history",
        ready: () => true,
        load: () => import("ui/entries/settings-history"),
      },
      {
        name: "agent",
        ready: () => Boolean(this.snapshots.snapshot),
        load: () => import("ui/entries/settings"),
      },
      {
        name: "agent-defaults",
        ready: () => Boolean(this.snapshots.snapshot),
        load: () => import("ui/entries/settings-defaults"),
      },
      {
        name: "prompt",
        ready: () => Boolean(this.snapshots.snapshot),
        load: () => import("ui/entries/settings-prompts"),
      },
    ],
  );

  private destination = parseSettingsDestination(
    new URLSearchParams(window.location.search).get("destination"),
  );
  private destinationUnlisten: (() => void) | undefined;
  private destinationGeneration = 0;

  async initialize(): Promise<void> {
    await this.attachment.initialize();
    if (this.destination) this.view.destination = this.destination;
    if (this.destination === "session-history") void this.history.load(0);
  }

  private get view(): LensSettingsView {
    const view = this.querySelector("lens-settings-view");
    if (!(view instanceof LensSettingsView)) throw new Error("Missing settings view");
    return view;
  }

  protected createRenderRoot(): HTMLElement {
    return this;
  }
  connectedCallback(): void {
    super.connectedCallback();
    this.accessibility.setActive(true);
    const generation = ++this.destinationGeneration;
    void this.port
      .subscribeToSettingsDestination((destination) => {
        if (generation !== this.destinationGeneration) return;
        this.destination = destination;
        if (this.attachment.stage === "active") this.view.destination = destination;
        if (destination === "session-history") void this.history.load(0);
      })
      .then((unlisten) => {
        if (generation === this.destinationGeneration) this.destinationUnlisten = unlisten;
        else unlisten();
      })
      .catch((error) => {
        this.aboutOpenError = `Unable to receive Settings navigation: ${String(error)}`;
      });
    this.addEventListener("lens-settings-intent", this.handleSettingsIntent);
  }
  disconnectedCallback(): void {
    super.disconnectedCallback();
    this.destinationGeneration += 1;
    this.mcpCatalogGeneration += 1;
    this.mcpCatalogKey = "";
    this.destinationUnlisten?.();
    this.destinationUnlisten = undefined;

    this.removeEventListener("lens-settings-intent", this.handleSettingsIntent);
  }
  private refreshMcpCatalogs(snapshot: import("../types").AppSnapshot): void {
    const key = JSON.stringify([
      snapshot.config,
      snapshot.agent_selection,
      snapshot.lens.operation_id,
      snapshot.lens.agent?.session_id,
      snapshot.lens.stage,
      snapshot.lens.live?.lifecycle,
    ]);
    if (key === this.mcpCatalogKey) return;
    this.mcpCatalogKey = key;
    this.mcpToolCatalogs = [];
    const generation = ++this.mcpCatalogGeneration;
    void this.port
      .getMcpServerToolCatalogs()
      .then((catalogs) => {
        if (generation === this.mcpCatalogGeneration && this.isConnected)
          this.mcpToolCatalogs = catalogs;
      })
      .catch(() => {
        // Unavailable cached discovery remains "Not loaded"; never start a connection.
      });
  }

  protected update(changed: Map<PropertyKey, unknown>): void {
    super.update(changed);
    if (this.attachment.stage !== "active") return;
    const view = this.view;
    view.history = this.history.state;
    const snapshot = this.snapshots.snapshot;
    if (snapshot) this.refreshMcpCatalogs(snapshot);
    view.mcpToolCatalogs = this.mcpToolCatalogs;
    view.dataset.platform = this.platform;
    view.snapshotStatus = snapshotStatus(snapshot, this.snapshots.connection);
    view.model = snapshot
      ? settingsViewModel(
          this.platform,
          snapshot,
          this.accessibility.state,
          this.commands.state,
          this.snapshots.connection,
          this.commands.states,
        )
      : undefined;
    view.feedback = settingsFeedback(this.commands.state);
    view.aboutOpenError = this.aboutOpenError;
    view.permission = this.accessibility.state;
    view.commandPending = this.commands.state.stage === "pending";
  }

  private handleSettingsIntent = async (event: CustomEvent<SettingsIntent>): Promise<void> => {
    event.stopPropagation();
    if (this.attachment.stage !== "active") return;
    const intent = event.detail;
    if (
      intent.type === "list-history" ||
      intent.type === "open-history" ||
      intent.type === "delete-history" ||
      intent.type === "delete-all-history" ||
      intent.type === "sync-history"
    ) {
      await this.history.handle(intent);
      return;
    }
    if (intent.type === "open-about") {
      this.aboutOpenError = "";
      try {
        await this.port.showAbout();
      } catch (error) {
        this.aboutOpenError = `Unable to open About: ${String(error)}`;
      }
      return;
    }
    if (
      !this.snapshots.snapshot &&
      intent.type !== "request-source-access" &&
      intent.type !== "open-screen-recording-settings"
    )
      return;
    const identity: CommandIdentity =
      intent.type === "update-managed-agent"
        ? { scope: "settings", type: intent.type, agent: intent.agent }
        : { scope: "settings", type: intent.type };
    switch (intent.type) {
      case "set-mcp-apps-servers":
        await this.commands.run(identity, () => this.port.setMcpAppsServers(intent.servers));
        return;
      case "reset-mcp-presets": {
        const approved = await this.port.confirmAction(
          "Remove all external MCP presets, their saved settings and unsaved MCP drafts. lens_rich_content remains available. Agent Presets and Prompt Presets are unchanged. The current Agent connection will close.",
          "Reset MCP Presets?",
        );
        if (!approved) return;
        await this.commands.run(identity, async () => {
          await this.port.setMcpAppsServers([]);
          const editor =
            this.view.shadowRoot?.querySelector<import("ui/entries/settings").LensMcpAppSettings>(
              "lens-mcp-app-settings",
            );
          editor?.acceptResetPresets();
        });
        return;
      }
      case "choose-external-executable": {
        const editor =
          this.view.shadowRoot?.querySelector<LensAgentSettings>("lens-agent-settings");
        if (!editor) return;
        await this.commands.run(identity, async () => {
          const selected = await this.port.chooseExternalExecutable(intent.defaultPath);
          if (selected) editor.acceptExternalExecutable(selected, intent.draftRevision);
        });
        return;
      }
      case "save-external-agent":
        await this.commands.run(identity, () => this.port.saveExternalAgent(intent.profile));
        return;
      case "reset-agent-presets": {
        const approved = await this.port.confirmAction(
          "Added presets, edits and unsaved drafts will be removed. GitHub Copilot, Google Antigravity, Goose and Grok Build will be restored to their original settings. Claude Code, ChatGPT Codex, prompts and the working directory will not change. If the selected preset is reset, Lens will disconnect it. Select an agent again to verify its connection.",
          "Reset presets?",
        );
        if (!approved) return;
        await this.commands.run(identity, async () => {
          const config = await this.port.resetExternalAgents();
          const editor =
            this.view.shadowRoot?.querySelector<LensAgentSettings>("lens-agent-settings");
          editor?.acceptResetPresets(config.external_agents ?? [], config.agent);
        });
        return;
      }
      case "delete-external-agent":
        await this.commands.run(identity, () => this.port.deleteExternalAgent(intent.id));
        return;
      case "update-prompt-presets": {
        const change = intent.change;
        if (change.type === "delete" || change.type === "reset_all") {
          const approved = await this.port.confirmAction(
            change.type === "delete"
              ? "Delete this saved preset? If it is in use, the first remaining preset will be used. Unsaved drafts remain available until you leave Settings."
              : "Reset all presets? All added presets, saved edits and unsaved drafts will be deleted. The bundled presets will be restored and Conceptual will be used.",
            change.type === "delete" ? "Delete Prompt Preset" : "Reset All Presets",
          );
          if (!approved) return;
        }
        const previousIds = new Set(
          this.snapshots.snapshot?.config.prompt_presets.presets.map((preset) => preset.id),
        );
        await this.commands.run(
          identity,
          async () => {
            const config = await this.port.updatePromptPresets(change);
            if (change.type === "reset_all") {
              const editor = this.view.shadowRoot?.querySelector("lens-prompt-settings") as
                | import("ui/entries/settings-prompts").LensPromptSettings
                | null;
              editor?.acceptResetPresets(config.prompt_presets);
            }
            if (change.type === "create") {
              const created = [...config.prompt_presets.presets]
                .reverse()
                .find((preset) => !previousIds.has(preset.id));
              if (created) {
                const editor = this.view.shadowRoot?.querySelector("lens-prompt-settings") as
                  | import("ui/entries/settings-prompts").LensPromptSettings
                  | null;
                editor?.openCreatedPreset(config.prompt_presets, created.id);
              }
            }
          },
          "Prompt presets updated.",
        );
        return;
      }
      case "preview-agent-model": {
        const selection = this.snapshots.snapshot?.agent_selection;
        if (!selection?.operation_id) return;
        await this.commands.run(identity, () =>
          this.port.previewAgentModel(
            selection.operation_id!,
            intent.configId,
            intent.value,
            selection.catalog_generation,
            selection.catalog_revision,
          ),
        );
        return;
      }
      case "save-agent-defaults": {
        const snapshot = this.snapshots.snapshot;
        const selection = snapshot?.agent_selection;
        if (!selection?.operation_id) return;
        await this.commands.run(
          identity,
          () =>
            this.port.setAgentDefaults(
              selection.operation_id!,
              intent.defaults,
              selection.catalog_generation,
              selection.catalog_revision,
            ),
          "Shared Agent settings saved.",
        );
        return;
      }
      case "select-agent":
        await this.commands.run(identity, () => this.port.setAgent(intent.agent));
        return;
      case "update-managed-agent":
        await this.commands.run(identity, async () => {
          const runtime = await this.port.updateManagedAgent(intent.agent);
          return runtime.message ?? `${agentLabel(intent.agent)} is up to date.`;
        });
        return;
      case "authenticate-agent-selection":
        await this.commands.run(identity, () =>
          this.port.authenticateAgentSelection(intent.methodId),
        );
        return;
      case "reauthenticate-agent-selection": {
        const agent = this.snapshots.snapshot
          ? selectedAgent(this.snapshots.snapshot.agent_selection)
          : undefined;
        if (!agent) return;
        if (!this.snapshots.snapshot?.agent_selection.supports_logout) return;
        const label = agentLabel(agent, this.snapshots.snapshot?.config.external_agents);
        const approved = await this.port.confirmAction(
          `Reauthentication signs out of ${label} first. Continue?`,
          `Reauthenticate ${label}`,
        );
        if (!approved) return;
        await this.commands.run(identity, () => this.port.reauthenticateAgentSelection());
        return;
      }
      case "sign-out-agent-selection": {
        const agent = this.snapshots.snapshot
          ? selectedAgent(this.snapshots.snapshot.agent_selection)
          : undefined;
        if (!agent) return;
        if (!this.snapshots.snapshot?.agent_selection.supports_logout) return;
        const label = agentLabel(agent, this.snapshots.snapshot?.config.external_agents);
        const approved = await this.port.confirmAction(
          `Sign out of ${label}? This changes the authentication used by its existing CLI.`,
          `Sign Out of ${label}`,
        );
        if (!approved) return;
        await this.commands.run(identity, () => this.port.signOutAgentSelection());
        return;
      }
      case "save-agent-prompt-template":
        await this.commands.run(
          identity,
          () => this.port.setAgentPromptTemplate(intent.agentPromptTemplate),
          "Agent prompt template updated.",
        );
        return;
      case "reset-agent-prompt-template": {
        const approved = await this.port.confirmAction(
          "Reset every Agent Prompt section to the built-in defaults?",
          "Reset Agent Prompt Template",
        );
        if (!approved) return;
        await this.commands.run(
          identity,
          () => this.port.resetAgentPromptTemplate(),
          "Agent prompt template reset to the built-in defaults.",
        );
        return;
      }
      case "choose-directory":
        await this.chooseDirectory(identity);
        return;
      case "open-screen-recording-settings":
        await this.commands.run(
          identity,
          () => this.port.openScreenRecordingSettings(),
          "Manage Screen & System Audio Recording access in System Settings.",
        );
        return;
      case "request-source-access":
        await this.commands.run(
          identity,
          () => this.accessibility.request(intent.capability),
          "Access was requested. Lens will check the current capability state again.",
        );
        return;
    }
  };

  private async chooseDirectory(identity: CommandIdentity): Promise<void> {
    await this.commands.run(identity, async () => {
      const selected = await this.port.chooseDirectory(
        this.snapshots.snapshot?.config.working_directory,
      );
      if (!selected) return;
      await this.port.setWorkingDirectory(selected);
      return "Working directory updated.";
    });
  }
}
