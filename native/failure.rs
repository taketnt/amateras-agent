//! Named failures for callers that need to distinguish causes without
//! interpreting display text. Only known type names participate in matching.
use std::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub name: &'static str,
    pub parents: &'static [&'static str],
}
impl Kind {
    pub fn is_a(self, base: &str) -> bool {
        self.name == base || self.parents.contains(&base)
    }
}
pub fn is_a(name: &str, base: &str) -> bool {
    name == base || lookup(name).is_some_and(|kind| kind.is_a(base))
}

/// Error text can contain user input. Require a redactor before exporting it.
pub trait NamedFailure: Error + Send + Sync + 'static {
    const KIND: Kind;
    fn snapshot(&self, redact: impl Fn(&str) -> String) -> serde_json::Value {
        serde_json::json!({"type":Self::KIND.name,"message":redact(&self.to_string())})
    }
}

macro_rules! named {
    ($(@ $alias:ident: [$($base:literal),+],)* $($name:ident: [$($parent:literal),+],)*) => {
        pub mod failures {
            use $crate::native::failure::{Kind,NamedFailure};
            $(
                pub use super::$alias;
                impl NamedFailure for $alias{
                    const KIND:Kind=Kind{name:stringify!($alias),parents:&[$($base),+]};
                }
            )*
            $(
                pub struct $name {
                    message:String,
                    source:Option<Box<dyn std::error::Error+Send+Sync>>,
                }
                impl $name {
                    pub fn new(message:impl Into<String>)->Self{
                      Self{message:message.into(),source:None}
                    }
                    pub fn caused_by(mut self,error:impl std::error::Error+Send+Sync+'static)->Self{
                      self.source=Some(Box::new(error));
                      self
                    }
                }
                impl std::fmt::Debug for $name{
                    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
                       f.debug_struct(stringify!($name)).finish_non_exhaustive()
                    }
                }
                impl std::fmt::Display for $name{
                    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
                        f.write_str(&self.message)
                    }
                }
                impl std::error::Error for $name{
                    fn source(&self)->Option<&(dyn std::error::Error+'static)>{
                        self.source.as_deref().map(|e|e as &(dyn std::error::Error+'static))
                    }
                }
                impl NamedFailure for $name{
                    const KIND:Kind=Kind{name:stringify!($name),parents:&[$($parent),+]};
                }
            )*
        }
    }
}
pub(crate) use named;

macro_rules! kinds {
    ($(($($part:ident)::+) => [$($name:ident),+]),+ $(,)?) => {
        pub fn lookup(name:&str)->Option<Kind>{
            $( {
                use crate::$( $part )::+ ::failures;
                $( if name==stringify!($name){return Some(failures::$name::KIND)} )+
            } )+
            None
        }
        pub fn identify(error:&(dyn Error+'static))->Option<Kind>{
            $( {
                use crate::$( $part )::+ ::failures;
                $( if error.is::<failures::$name>(){return Some(failures::$name::KIND)} )+
            } )+
            None
        }
    }
}
kinds! {
    (acp_adapter::gateway_commands) => [CommandRefused],
    (agent::anthropic_credentials) => [KeychainUnreadableError],
    (agent::auxiliary_unavailable) => [AuxiliaryClientUnavailable, ProviderNotConfiguredError],
    (agent::background_review) => [ReviewMediaUnsupported],
    (agent::checkpoints::file_versions) => [FileVersionError],
    (agent::checkpoints::pruning) => [PruneError],
    (agent::codex_responses_adapter) => [CodexUnsupportedVideoError],
    (agent::compaction::summary) => [StaleHeldHistory],
    (agent::credential_pool_admin) => [CredentialNotSavedError],
    (agent::delegation_provider) => [DelegationRouteError],
    (agent::errors) => [EmptyStreamError, RedirectRefusedError, MoAPresetNotFoundError, InvalidProviderResponseError],
    (agent::frozen_value) => [Unfreezable],
    (agent::lsp::protocol) => [LSPProtocolError],
    (agent::media_input) => [MediaUnavailable],
    (agent::monitoring::otlp_exporter) => [OTLPUnavailable],
    (agent::runtime_session_store) => [WorkerPersistenceError, WorkerRPCRefused, WorkerOwnerUnavailable, WorkerReceiptTimeout, WorkerOwnerChanged],
    (agent::secret_sources::bitwarden) => [BitwardenConfigError],
    (agent::subagents::registry) => [StoppedBeforeStart],
    (agent::subagents::worktree) => [WorktreeUnavailable],
    (agent::turn_api_request) => [RequestDeferred],
    (approval::detection::parser_budget) => [ParserBudgetExceeded],
    (approval::tool_policy) => [ToolPolicyUnavailable],
    (bots::desktop::install) => [InstallBusy],
    (bots::desktop::lease) => [HumanHasControl],
    (bots::live_delivery) => [PreDialError, MailboxUnusable],
    (bots::relay) => [MailboxBusyError],
    (browser::exec_workspace) => [UnshowableWorkspaceFile],
    (browser::supervisor_capture) => [CapturedCDPInvalid],
    (cron::blueprint_catalog) => [BlueprintFillError],
    (cron::job_definition) => [PausedDraftConflict],
    (cron::lifecycle_guard) => [GatewayLifecycleBlocked],
    (cron::scheduler) => [CronPromptInjectionBlocked],
    (cron::scheduler_authority) => [CronExecutionUnknown],
    (cron::skill_blueprints) => [BlueprintError],
    (gateway::hosted_room_discussion) => [DiscussionPolicyError, DiscussionValidationError, DiscussionReconstructionError],
    (gateway::hosted_room_execution_policy) => [RoomExecutionPolicyError],
    (gateway::hosted_room_peer) => [HostedRoomPeerError, HostedRoomGrantError],
    (gateway::outbound::senders) => [SharedBotTargetRefused],
    (gateway::platforms::api_server_room_grants) => [RoomGrantReauthorizationRequired],
    (gateway::platforms::webhook_replay) => [LedgerUnavailable],
    (gateway::relay::__init__) => [ProvisionRefused],
    (gateway::relay::egress) => [RelayRouteUnknown],
    (gateway::relay::transport) => [RelayCredentialsMissing],
    (gateway::run) => [MultiplexConfigError, HygieneTurnHoldExceeded],
    (gateway::run_platform_reconcile) => [PlatformConfigUnreadable],
    (gateway::run_runtime) => [ProfileOwnershipRetained],
    (gateway::run_runtime_listener) => [ApiPortError],
    (gateway::run_turn_setup_guard) => [PreagentSetupTimeout],
    (gateway::runtime_ownership) => [OwnershipConflict],
    (gateway::session_claim_return) => [ClaimReturned],
    (gateway::session_events) => [Overtaken],
    (gateway::session_identity) => [IdentityUnresolved],
    (gateway::session_managed_worker) => [ManagedExecutionUnknown],
    (gateway::status_lock_dir) => [ScopedLockDirUnusable],
    (gateway::systemd_scope) => [RestartSafeScopeUnavailable],
    (gateway::turn_context) => [TurnAbandoned],
    (gateway::turn_setup_io) => [ExecutorShutdownError],
    (gateway::webapp_listener) => [ListenAddressError, BrowserCredentialError],
    (hermes_cli::_old_updater) => [RetiredUpdaterHook],
    (hermes_cli::active_sessions) => [ActiveSessionRegistryError],
    (hermes_cli::agent_plugins) => [AgentPluginError],
    (hermes_cli::backup) => [BackupInProgressError],
    (hermes_cli::config) => [InvalidUserConfigError],
    (hermes_cli::config_effective) => [RootConfigUnavailable],
    (hermes_cli::config_home) => [HomeInitializationError],
    (hermes_cli::env_loader) => [DotenvNotUtf8],
    (hermes_cli::gateway_agent) => [ClipRefused],
    (hermes_cli::gateway_connections_normalize) => [ConnectionStoreError, ConnectionStoreBusy],
    (hermes_cli::gateway_migrate_backends_apply) => [StepFailed],
    (hermes_cli::gateway_migrate_backends_host) => [FileChangedSinceBackup],
    (hermes_cli::gateway_owner_restart) => [SuccessorWaitStopped],
    (hermes_cli::gateway_plugin_commands) => [CatalogUnavailable],
    (hermes_cli::gateway_queue) => [QueueOutcomeUnknown],
    (hermes_cli::gateway_runtime) => [OverlayOutsideScope],
    (hermes_cli::gateway_runtime_service_identity) => [LogonOnlyTask],
    (hermes_cli::kanban_db) => [AttachmentTooLarge, ArtifactPreservationError],
    (hermes_cli::kanban_worker_preflight) => [ProfileConfigUnavailable],
    (hermes_cli::local_runtime::binaries) => [BinaryResolutionError],
    (hermes_cli::model_assignment) => [ModelAssignmentRejected],
    (hermes_cli::plugin_host_wire) => [PluginHostUnavailable, PluginHostUnsupported, HostCallableReleased],
    (hermes_cli::plugin_packs) => [PackError],
    (hermes_cli::plugin_provider_requests) => [ProviderNotSignedIn],
    (hermes_cli::plugin_sdk::activation) => [ProviderRefused],
    (hermes_cli::plugin_sdk::delivery) => [UninspectableEvent],
    (hermes_cli::plugins) => [PluginToolOverrideError],
    (hermes_cli::plugins_admission) => [AdmissionRefused],
    (hermes_cli::plugins_cmd) => [PluginRunsProfile],
    (hermes_cli::plugins_loader) => [PluginLoadTimeout, PluginHomeMoved],
    (hermes_cli::profile_distribution) => [DistributionError],
    (hermes_cli::profile_provision_gateway) => [GatewayCreateError],
    (hermes_cli::profile_transfer_receive) => [NameTaken],
    (hermes_cli::projects_db) => [DiscoveryPolicyChanged],
    (hermes_cli::provider_auth_health) => [TransientAuthEvalError],
    (hermes_cli::release_channels) => [ChannelError, ChannelNotFound],
    (hermes_cli::sqlite_safe_read) => [UntrackableConnectionError, LiveConnectionError],
    (hermes_cli::ui_preferences) => [PreferencesError, PreferencesBusy],
    (hermes_cli::update_cancel_gate) => [CancelGateError],
    (hermes_cli::update_cmd_posix_pause) => [PauseRefused],
    (hermes_cli::update_lock) => [MarkerBusy],
    (hermes_cli::update_pause_record) => [RecordConflict, RecordBusy, RetiredUnknown, RecordUnknown],
    (hermes_cli::web_routers::backend_migration) => [UnknownProfile],
    (hermes_cli::web_server_session_relay) => [TicketProfileMismatch],
    (hermes_cli::webapp_access) => [WebappAccessError],
    (hermes_cli::worktree_archive) => [ArchiveError],
    (persistence::core::admin) => [SessionRecoveryError, SessionRecoverySafetyError, SessionRecoverySourceError],
    (persistence::core::errors) => [DiskFull, PermanentStoreError, StoreQuarantined, MalformedSchema, StoreUnavailable],
    (persistence::core::io_guard) => [StorageIOUnderMemoryLock],
    (persistence::gateway::hosted_rooms) => [HostedRoomRefusal, OwedRevokesFullError, EventAttachmentConflictError, AuthoritySupersededError, ReplicaError, DriverValidationError, AttachmentQuotaError, AttachmentIntegrityError],
    (persistence::sqlite::_state::dbfile) => [RetiredGenerationCaptureError],
    (persistence::sqlite::_state::errors) => [CompressionSessionBusyError, SessionCompressionInProgressError, PruneRowUnresolvedError, PruneRowStaleError, HeldRowRewrittenError, SessionTurnLeaseLostError, SessionActiveWriteGuardError, StateDbReplacedError, DeletedWalGenerationError],
    (persistence::sqlite::admin::_lost_and_found) => [LostAndFoundError],
    (persistence::sqlite::admin::_reconcile) => [BrowseBudgetExceeded],
    (persistence::sqlite::conversation::_store::rewind) => [RewindTargetUnavailableError],
    (plugins::secret_store::__init__) => [SecretStoreRefused],
    (session_rules::hosted_rooms) => [WorkRecordError, InvalidStoredWorkRecord, WorkRecordCapacityError, WorkRecordPrefixError],
    (terminal_backends::environment) => [FileFetchError],
    (terminal_backends::hosted_scope) => [CrossAgentHandleRefused, HostedSandboxRequired],
    (terminal_backends::terminal_scope) => [TerminalPolicyUnavailable],
    (tools::builtin::files::extract) => [ExtractionError],
    (tools::connectors::gateway::errors) => [GatewayAuthError, GatewayUnavailable, IdempotencyConflict],
    (tools::connectors::mcp_oauth) => [AttemptCanceled],
    (tools::connectors::operation) => [IllegalTransition],
    (tools::image_generation_tool) => [ImageGenerationInterrupted],
    (tools::mcp::auth::flows) => [OAuthNonInteractiveError],
    (tools::mcp::auth::storage) => [RefreshFenceTimeout],
    (tools::mcp::errors) => [NodeAbiMismatchError, InvalidMcpUrlError, NonMcpEndpointError],
    (tools::mcp::transport) => [LiveEndpointUnavailable],
    (tools::registry) => [CheckFnTimeout],
    (tools::skill_revocation) => [SkillRevoked],
    (tools::website_policy) => [WebsitePolicyError],
    (utils::url_safety) => [SSRFConnectionBlocked],
}

/// Walk only a bounded number of causes, including io::Error's inner
/// payload, which can otherwise disappear when following Error::source.
pub fn first_named_cause(mut error: &(dyn Error + 'static)) -> Option<Kind> {
    for _ in 0..32 {
        if let Some(kind) = identify(error) {
            return Some(kind);
        }
        if let Some(inner) = error
            .downcast_ref::<std::io::Error>()
            .and_then(|e| e.get_ref())
        {
            error = inner;
        } else {
            error = error.source()?
        }
    }
    None
}
