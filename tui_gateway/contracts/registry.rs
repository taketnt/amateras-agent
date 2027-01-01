use super::{
    base::Request,
    canonical::Cancel,
    canonical_hello::ClientHello,
    canonical_sessions::{Create, Submit},
    canonical_stored_reads::Transcript,
};
impl Request for super::profiles_vault_complete_foreign_subagents::CompleteSlash<'_> {
    const METHOD: &'static str = "complete.slash";
}
impl Request for super::profiles_vault_complete_foreign_subagents::CompletePath<'_> {
    const METHOD: &'static str = "complete.path";
}
impl Request for Create<'_> {
    const METHOD: &'static str = "session.create";
}
impl Request for Submit<'_> {
    const METHOD: &'static str = "prompt.submit";
}
impl Request for Cancel<'_> {
    const METHOD: &'static str = "prompt.cancel";
}
impl Request for ClientHello {
    const METHOD: &'static str = "client.hello";
}
impl Request for Transcript<'_> {
    const METHOD: &'static str = "session.transcript";
}
impl Request for super::canonical_sessions::Approval<'_> {
    const METHOD: &'static str = "approval.respond";
}
impl Request for super::liveness::ClientCapabilities {
    const METHOD: &'static str = "client.capabilities";
}

use super::base::{Model, Problem, Spec, Violation};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Method,
    Canonical,
    Namespace,
    ServerRequest,
    Event,
}

pub struct Contract {
    pub kind: Kind,
    pub name: &'static str,
    pub input: &'static Model,
    pub output: Option<&'static Model>,
}

/// The shared owner overrides some classic methods with a different envelope.
pub fn lookup(kind: Kind, name: &str) -> Option<&'static Contract> {
    CONTRACTS.iter().find(|c| c.kind == kind && c.name == name)
}

pub fn v1(name: &str) -> Option<&'static Contract> {
    lookup(Kind::Canonical, name)
        .or_else(|| lookup(Kind::Method, name))
        .or_else(|| {
            let (id, method) = name.strip_prefix("plugin.")?.split_once('.')?;
            if id.is_empty() || method.is_empty() {
                return None;
            }
            lookup(Kind::Namespace, "plugin.{plugin_id}.{name}")
        })
}

impl Contract {
    pub fn check_input(&self, value: &Value) -> Result<(), Violation> {
        self.input.check(value)
    }
    pub fn check_output(&self, value: &Value) -> Result<(), Violation> {
        match self.output {
            Some(model) => model.check(value),
            None if self.kind == Kind::Namespace => Ok(()),
            None => Err(Violation {
                model: self.input.name,
                path: String::new(),
                problem: Problem::Invalid,
            }),
        }
    }

    /// Only handler-independent errors belong in the dispatcher's refusal.
    /// Classic dispatch reserves 4000 for unknown keys. For canonical 4001,
    /// shared methods leave missing keys to the handler, exclusive methods
    /// leave value checks to it.
    pub fn param_problems(&self, params: &Value) -> Vec<Violation> {
        let canonical = matches!(self.kind, Kind::Canonical | Kind::Namespace);
        let shared = lookup(Kind::Method, self.name).is_some();
        let mut errors = Vec::new();
        self.input.visit(params, "", &mut |path, problem| {
            let reject = match problem {
                Problem::Unknown => true,
                Problem::Missing => canonical && !shared,
                Problem::Invalid => canonical && shared,
            };
            if reject {
                errors.push(Violation {
                    model: self.input.name,
                    path: path.to_owned(),
                    problem,
                })
            }
        });
        errors
    }
}

/// Closed set of names within a single transport. The same name on two
/// transports is intentional and does not count as a duplicate.
pub fn compare_names<'a>(
    kind: Kind,
    actual: impl IntoIterator<Item = &'a str>,
) -> NameDifferences<'a> {
    let expected: BTreeSet<_> = CONTRACTS
        .iter()
        .filter(|c| c.kind == kind)
        .map(|c| c.name)
        .collect();
    let mut seen = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for name in actual {
        if !seen.insert(name) {
            duplicates.insert(name);
        }
    }
    NameDifferences {
        missing: seen.difference(&expected).copied().collect(),
        orphaned: expected.difference(&seen).copied().collect(),
        duplicates: duplicates.into_iter().collect(),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct NameDifferences<'a> {
    pub missing: Vec<&'a str>,
    pub orphaned: Vec<&'a str>,
    pub duplicates: Vec<&'a str>,
}

// Wire definitions for the supported gateway operations.
use super::canonical::wire as canonical;
use super::canonical_hello::wire as canonical_hello;
use super::canonical_projections::wire as canonical_projections;
use super::canonical_sessions::wire as canonical_sessions;
use super::canonical_stored_reads::wire as canonical_stored_reads;
use super::common::wire as common;
use super::config_free_tier_control::wire as config_free_tier_control;
use super::connectors_operation::wire as connectors_operation;
use super::events::wire as events;
use super::groups_bot_relay::wire as groups_bot_relay;
use super::liveness::wire as liveness;
use super::profiles_vault_complete_foreign_subagents::wire as profiles_vault_complete_foreign_subagents;
use super::prompt_voice::wire as prompt_voice;
use super::provider_auth::wire as provider_auth;
use super::server_requests::wire as server_requests;
use super::sessions::wire as sessions;

const fn rpc<I: Spec, O: Spec>(kind: Kind, name: &'static str) -> Contract {
    Contract {
        kind,
        name,
        input: &I::MODEL,
        output: Some(&O::MODEL),
    }
}
const fn incoming<I: Spec>(kind: Kind, name: &'static str) -> Contract {
    Contract {
        kind,
        name,
        input: &I::MODEL,
        output: None,
    }
}

pub const PLUGIN_CAPABILITY: &str = "plugin-rpc-v1";
pub static CONTRACTS: &[Contract] = &[
    rpc::<
        profiles_vault_complete_foreign_subagents::CompletePathParams,
        profiles_vault_complete_foreign_subagents::CompletionItemsResult,
    >(Kind::Method, "complete.path"),
    rpc::<
        profiles_vault_complete_foreign_subagents::CompleteSlashParams,
        profiles_vault_complete_foreign_subagents::CompleteSlashResult,
    >(Kind::Method, "complete.slash"),
    rpc::<
        crate::contracts::tools_commands::wire::AgentsListParams,
        crate::contracts::tools_commands::wire::AgentsListResult,
    >(Kind::Method, "agents.list"),
    rpc::<
        crate::contracts::tools_commands::wire::BrowserManageParams,
        crate::contracts::tools_commands::wire::BrowserManageResult,
    >(Kind::Method, "browser.manage"),
    rpc::<
        crate::contracts::tools_commands::wire::CliExecParams,
        crate::contracts::tools_commands::wire::CliExecResult,
    >(Kind::Method, "cli.exec"),
    rpc::<
        crate::contracts::tools_commands::wire::CommandDispatchParams,
        crate::contracts::tools_commands::wire::CommandDispatchResult,
    >(Kind::Method, "command.dispatch"),
    rpc::<
        crate::contracts::tools_commands::wire::CommandResolveParams,
        crate::contracts::tools_commands::wire::CommandResolveResult,
    >(Kind::Method, "command.resolve"),
    rpc::<
        crate::contracts::tools_commands::wire::CommandsCatalogParams,
        crate::contracts::tools_commands::wire::CommandsCatalogResult,
    >(Kind::Method, "commands.catalog"),
    rpc::<
        crate::contracts::tools_commands::wire::ConfigShowParams,
        crate::contracts::tools_commands::wire::ConfigShowResult,
    >(Kind::Method, "config.show"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorAccountsParams,
        crate::contracts::connectors::wire::ConnectorAccountsResult,
    >(Kind::Method, "connectors.accounts"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorAccountsRemoveParams,
        crate::contracts::connectors::wire::ConnectorAccountsRemoveResult,
    >(Kind::Method, "connectors.accounts.remove"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorAccountsRenameParams,
        crate::contracts::connectors::wire::ConnectorAccountRow,
    >(Kind::Method, "connectors.accounts.rename"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::connectors::wire::ConnectorsCatalogResult,
    >(Kind::Method, "connectors.catalog"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorsConnectParams,
        crate::contracts::connectors::wire::ConnectorsConnectResult,
    >(Kind::Method, "connectors.connect"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorsListParams,
        crate::contracts::connectors::wire::ConnectorsListResult,
    >(Kind::Method, "connectors.list"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::connectors::wire::ConnectorPolicyGetResult,
    >(Kind::Method, "connectors.policy.get"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorPolicySetParams,
        crate::contracts::connectors::wire::ConnectorPolicySetResult,
    >(Kind::Method, "connectors.policy.set"),
    rpc::<
        crate::contracts::connectors::wire::ConnectorToolsParams,
        crate::contracts::connectors::wire::ConnectorToolsResult,
    >(Kind::Method, "connectors.tools"),
    rpc::<
        crate::contracts::tools_commands::wire::CronManageParams,
        crate::contracts::tools_commands::wire::CronManageResult,
    >(Kind::Method, "cron.manage"),
    rpc::<
        crate::contracts::billing_delegation_pets::wire::DelegationPauseParams,
        crate::contracts::billing_delegation_pets::wire::DelegationPauseResult,
    >(Kind::Method, "delegation.pause"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::billing_delegation_pets::wire::DelegationStatusResult,
    >(Kind::Method, "delegation.status"),
    rpc::<
        crate::contracts::tools_commands::wire::InsightsGetParams,
        crate::contracts::tools_commands::wire::InsightsGetResult,
    >(Kind::Method, "insights.get"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::LearningNodeParams,
        crate::contracts::tools_mcp_plugins::wire::LearningMutationResult,
    >(Kind::Method, "learning.delete"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::LearningNodeParams,
        crate::contracts::tools_mcp_plugins::wire::LearningDetailResult,
    >(Kind::Method, "learning.detail"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::LearningEditParams,
        crate::contracts::tools_mcp_plugins::wire::LearningMutationResult,
    >(Kind::Method, "learning.edit"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::LearningFramesParams,
        crate::contracts::tools_mcp_plugins::wire::LearningFramesResult,
    >(Kind::Method, "learning.frames"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::tools_mcp_plugins::wire::McpCatalogResult,
    >(Kind::Method, "mcp.catalog"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpServersAddParams,
        crate::contracts::tools_mcp_plugins::wire::McpServersAddResult,
    >(Kind::Method, "mcp.servers.add"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::tools_mcp_plugins::wire::McpServersListResult,
    >(Kind::Method, "mcp.servers.list"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpOauthCallbackParams,
        crate::contracts::tools_mcp_plugins::wire::McpOauthCallbackResult,
    >(Kind::Method, "mcp.servers.oauth.callback"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpOauthFlowParams,
        crate::contracts::tools_mcp_plugins::wire::McpOauthCancelResult,
    >(Kind::Method, "mcp.servers.oauth.cancel"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpOauthFlowParams,
        crate::contracts::tools_mcp_plugins::wire::McpOauthPollResult,
    >(Kind::Method, "mcp.servers.oauth.poll"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpOauthStartParams,
        crate::contracts::tools_mcp_plugins::wire::McpOauthStartResult,
    >(Kind::Method, "mcp.servers.oauth.start"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpServerNameParams,
        crate::contracts::tools_mcp_plugins::wire::McpServersRemoveResult,
    >(Kind::Method, "mcp.servers.remove"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpServersSetApiKeyParams,
        crate::contracts::tools_mcp_plugins::wire::McpServersSetApiKeyResult,
    >(Kind::Method, "mcp.servers.set_api_key"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::tools_mcp_plugins::wire::McpServersStatusResult,
    >(Kind::Method, "mcp.servers.status"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::McpServersTestParams,
        crate::contracts::tools_mcp_plugins::wire::McpServersTestResult,
    >(Kind::Method, "mcp.servers.test"),
    rpc::<
        crate::contracts::billing_delegation_pets::wire::MessageReactParams,
        crate::contracts::billing_delegation_pets::wire::MessageReactResult,
    >(Kind::Method, "message.react"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::PluginCatalogLookupParams,
        crate::contracts::tools_mcp_plugins::wire::PluginCatalogLookupResult,
    >(Kind::Method, "plugins.catalog.lookup"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::PluginsListParams,
        crate::contracts::tools_mcp_plugins::wire::PluginsListResult,
    >(Kind::Method, "plugins.list"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::PluginsManageParams,
        crate::contracts::tools_mcp_plugins::wire::PluginsManageResult,
    >(Kind::Method, "plugins.manage"),
    rpc::<
        crate::contracts::tools_commands::wire::ProcessKillParams,
        crate::contracts::tools_commands::wire::ProcessKillResult,
    >(Kind::Method, "process.kill"),
    rpc::<
        crate::contracts::tools_commands::wire::ProcessListParams,
        crate::contracts::tools_commands::wire::ProcessListResult,
    >(Kind::Method, "process.list"),
    rpc::<
        crate::contracts::tools_commands::wire::ProcessStopParams,
        crate::contracts::tools_commands::wire::ProcessStopResult,
    >(Kind::Method, "process.stop"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsAddFolderParams,
        crate::contracts::projects_pets::wire::ProjectResult,
    >(Kind::Method, "projects.add_folder"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsArchiveParams,
        crate::contracts::projects_pets::wire::ProjectsPayload,
    >(Kind::Method, "projects.archive"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsCreateParams,
        crate::contracts::projects_pets::wire::OptionalProjectResult,
    >(Kind::Method, "projects.create"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectIdParams,
        crate::contracts::projects_pets::wire::ProjectsPayload,
    >(Kind::Method, "projects.delete"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsDiscoverReposParams,
        crate::contracts::projects_pets::wire::ProjectsDiscoverReposResult,
    >(Kind::Method, "projects.discover_repos"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsForCwdParams,
        crate::contracts::projects_pets::wire::ProjectsForCwdResult,
    >(Kind::Method, "projects.for_cwd"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectIdParams,
        crate::contracts::projects_pets::wire::ProjectResult,
    >(Kind::Method, "projects.get"),
    rpc::<
        crate::contracts::common::wire::ProfileParams,
        crate::contracts::projects_pets::wire::ProjectsPayload,
    >(Kind::Method, "projects.list"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsProjectSessionsParams,
        crate::contracts::projects_pets::wire::ProjectsProjectSessionsResult,
    >(Kind::Method, "projects.project_sessions"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsRecordReposParams,
        crate::contracts::projects_pets::wire::ProjectsRecordReposResult,
    >(Kind::Method, "projects.record_repos"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectFolderParams,
        crate::contracts::projects_pets::wire::ProjectResult,
    >(Kind::Method, "projects.remove_folder"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsSetActiveParams,
        crate::contracts::projects_pets::wire::ActiveIdResult,
    >(Kind::Method, "projects.set_active"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsSetAgentsParams,
        crate::contracts::projects_pets::wire::ProjectResult,
    >(Kind::Method, "projects.set_agents"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectFolderParams,
        crate::contracts::projects_pets::wire::ProjectResult,
    >(Kind::Method, "projects.set_primary"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsTreeParams,
        crate::contracts::projects_pets::wire::ProjectsTreeResult,
    >(Kind::Method, "projects.tree"),
    rpc::<
        crate::contracts::projects_pets::wire::ProjectsUpdateParams,
        crate::contracts::projects_pets::wire::ProjectResult,
    >(Kind::Method, "projects.update"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::ReloadEnvParams,
        crate::contracts::tools_mcp_plugins::wire::ReloadEnvResult,
    >(Kind::Method, "reload.env"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::ReloadMcpParams,
        crate::contracts::tools_mcp_plugins::wire::ReloadMcpResult,
    >(Kind::Method, "reload.mcp"),
    rpc::<
        crate::contracts::tools_commands::wire::RollbackDiffParams,
        crate::contracts::tools_commands::wire::RollbackDiffResult,
    >(Kind::Method, "rollback.diff"),
    rpc::<
        crate::contracts::tools_commands::wire::RollbackListParams,
        crate::contracts::tools_commands::wire::RollbackListResult,
    >(Kind::Method, "rollback.list"),
    rpc::<
        crate::contracts::tools_commands::wire::RollbackRestoreParams,
        crate::contracts::tools_commands::wire::RollbackRestoreResult,
    >(Kind::Method, "rollback.restore"),
    rpc::<
        crate::contracts::tools_commands::wire::ShellExecParams,
        crate::contracts::tools_commands::wire::ShellExecResult,
    >(Kind::Method, "shell.exec"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::SkillsManageParams,
        crate::contracts::tools_mcp_plugins::wire::SkillsManageResult,
    >(Kind::Method, "skills.manage"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::SkillsReloadParams,
        crate::contracts::tools_mcp_plugins::wire::SkillsReloadResult,
    >(Kind::Method, "skills.reload"),
    rpc::<
        crate::contracts::tools_commands::wire::SlashExecParams,
        crate::contracts::tools_commands::wire::SlashExecResult,
    >(Kind::Method, "slash.exec"),
    rpc::<
        crate::contracts::billing_delegation_pets::wire::SubagentSteerParams,
        crate::contracts::billing_delegation_pets::wire::SubagentSteerResult,
    >(Kind::Method, "subagent.steer"),
    rpc::<
        crate::contracts::tools_commands::wire::SystemBatteryParams,
        crate::contracts::tools_commands::wire::SystemBatteryResult,
    >(Kind::Method, "system.battery"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::ToolsConfigureParams,
        crate::contracts::tools_mcp_plugins::wire::ToolsConfigureResult,
    >(Kind::Method, "tools.configure"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::_SessionScoped,
        crate::contracts::tools_mcp_plugins::wire::ToolsetsListResult,
    >(Kind::Method, "tools.list"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::_SessionScoped,
        crate::contracts::tools_mcp_plugins::wire::ToolsShowResult,
    >(Kind::Method, "tools.show"),
    rpc::<
        crate::contracts::tools_mcp_plugins::wire::_SessionScoped,
        crate::contracts::tools_mcp_plugins::wire::ToolsetsListResult,
    >(Kind::Method, "toolsets.list"),
    rpc::<
        crate::contracts::tools_commands::wire::CanonicalShellExecParams,
        crate::contracts::tools_commands::wire::ShellExecResult,
    >(Kind::Canonical, "shell.exec"),
    rpc::<prompt_voice::ApprovalPendingParams, prompt_voice::ApprovalPendingResult>(
        Kind::Method,
        "approval.pending",
    ),
    rpc::<prompt_voice::ApprovalReceivedParams, prompt_voice::ApprovalReceivedResult>(
        Kind::Method,
        "approval.received",
    ),
    rpc::<prompt_voice::ApprovalRespondParams, prompt_voice::ApprovalRespondResult>(
        Kind::Method,
        "approval.respond",
    ),
    rpc::<prompt_voice::ApprovalSaveRuleParams, prompt_voice::ApprovalSaveRuleResult>(
        Kind::Method,
        "approval.save_rule",
    ),
    rpc::<groups_bot_relay::BotDeliveryListParams, groups_bot_relay::BotDeliveryListResult>(
        Kind::Method,
        "bot_delivery.list",
    ),
    rpc::<groups_bot_relay::BotRelayDeliverParams, groups_bot_relay::BotRelayDeliverResult>(
        Kind::Method,
        "bot_relay.deliver",
    ),
    rpc::<groups_bot_relay::BotRelayOutboxDrainParams, groups_bot_relay::BotRelayOutboxDrainResult>(
        Kind::Method,
        "bot_relay.outbox.drain",
    ),
    rpc::<groups_bot_relay::BotRelayReplyParams, common::OkResult>(Kind::Method, "bot_relay.reply"),
    rpc::<groups_bot_relay::BotRelayRosterSyncParams, groups_bot_relay::BotRelayRosterSyncResult>(
        Kind::Method,
        "bot_relay.roster.sync",
    ),
    rpc::<prompt_voice::ClarifyLockParams, prompt_voice::ClarifyLockResult>(
        Kind::Method,
        "clarify.lock",
    ),
    rpc::<liveness::ClientActivityParams, common::EmptyResult>(Kind::Method, "client.activity"),
    rpc::<liveness::ClientCapabilitiesParams, liveness::ClientCapabilitiesResult>(
        Kind::Method,
        "client.capabilities",
    ),
    rpc::<config_free_tier_control::ConfigGetParams, config_free_tier_control::ConfigGetResult>(
        Kind::Method,
        "config.get",
    ),
    rpc::<config_free_tier_control::ConfigSetParams, config_free_tier_control::ConfigSetResult>(
        Kind::Method,
        "config.set",
    ),
    rpc::<
        connectors_operation::ConnectionRespondParams,
        connectors_operation::ConnectionRespondResult,
    >(Kind::Method, "connection.respond"),
    rpc::<
        connectors_operation::ConnectionOperationParams,
        connectors_operation::ConnectionOperationStatus,
    >(Kind::Method, "connectors.operation.status"),
    rpc::<
        connectors_operation::ConnectionOperationParams,
        connectors_operation::ConnectionWakeResult,
    >(Kind::Method, "connectors.operation.wake"),
    rpc::<prompt_voice::FileAttachParams, prompt_voice::FileAttachResult>(
        Kind::Method,
        "file.attach",
    ),
    rpc::<liveness::PingParams, liveness::GatewayCapabilitiesResult>(
        Kind::Method,
        "gateway.capabilities",
    ),
    rpc::<groups_bot_relay::GroupsApproveParams, groups_bot_relay::GroupsApproveResult>(
        Kind::Method,
        "groups.approve",
    ),
    rpc::<canonical::GroupsAttachmentDownloadParams, canonical::RoomAttachmentBytes>(
        Kind::Method,
        "groups.attachment.download",
    ),
    rpc::<canonical::GroupsAttachmentUploadParams, canonical::RoomAttachment>(
        Kind::Method,
        "groups.attachment.upload",
    ),
    rpc::<groups_bot_relay::GroupsCapabilitiesParams, groups_bot_relay::GroupsCapabilitiesResult>(
        Kind::Method,
        "groups.capabilities",
    ),
    rpc::<groups_bot_relay::GroupsContextParams, groups_bot_relay::GroupsContextResult>(
        Kind::Method,
        "groups.context",
    ),
    rpc::<groups_bot_relay::GroupsContinueParams, groups_bot_relay::GroupsContinueResult>(
        Kind::Method,
        "groups.continue",
    ),
    rpc::<groups_bot_relay::GroupsCreateParams, groups_bot_relay::GroupsCreateResult>(
        Kind::Method,
        "groups.create",
    ),
    rpc::<groups_bot_relay::GroupsDemoteParams, groups_bot_relay::GroupsDemoteResult>(
        Kind::Method,
        "groups.demote",
    ),
    rpc::<groups_bot_relay::GroupsDisbandParams, groups_bot_relay::GroupsDisbandResult>(
        Kind::Method,
        "groups.disband",
    ),
    rpc::<canonical::GroupsDiscardParams, canonical::GroupsDiscardResult>(
        Kind::Method,
        "groups.discard",
    ),
    rpc::<groups_bot_relay::GroupsListParams, groups_bot_relay::GroupsListResult>(
        Kind::Method,
        "groups.list",
    ),
    rpc::<groups_bot_relay::GroupsListParams, canonical::GroupsListAllResult>(
        Kind::Method,
        "groups.list_all",
    ),
    rpc::<groups_bot_relay::GroupsLogParams, groups_bot_relay::GroupsLogResult>(
        Kind::Method,
        "groups.log",
    ),
    rpc::<groups_bot_relay::GroupsMembersUpdateParams, groups_bot_relay::GroupsRenameResult>(
        Kind::Method,
        "groups.members.update",
    ),
    rpc::<groups_bot_relay::GroupsPeerInviteParams, groups_bot_relay::GroupsPeerInviteResult>(
        Kind::Method,
        "groups.peer.invite",
    ),
    rpc::<groups_bot_relay::GroupsPeerReachableParams, groups_bot_relay::GroupsPeerReachableResult>(
        Kind::Method,
        "groups.peer.reachable",
    ),
    rpc::<groups_bot_relay::GroupsPeerRegisterParams, groups_bot_relay::GroupsPeerRegisterResult>(
        Kind::Method,
        "groups.peer.register",
    ),
    rpc::<groups_bot_relay::GroupsPeerRevokeParams, groups_bot_relay::GroupsPeerRevokeResult>(
        Kind::Method,
        "groups.peer.revoke",
    ),
    rpc::<groups_bot_relay::GroupsPeerSeatParams, groups_bot_relay::GroupsPeerRegisterResult>(
        Kind::Method,
        "groups.peer.seat",
    ),
    rpc::<groups_bot_relay::GroupsPromoteParams, groups_bot_relay::GroupsPromoteResult>(
        Kind::Method,
        "groups.promote",
    ),
    rpc::<groups_bot_relay::GroupsRenameParams, groups_bot_relay::GroupsRenameResult>(
        Kind::Method,
        "groups.rename",
    ),
    rpc::<groups_bot_relay::GroupsReplicaStateParams, groups_bot_relay::GroupsReplicaStateResult>(
        Kind::Method,
        "groups.replica_state",
    ),
    rpc::<groups_bot_relay::GroupsReplicateParams, groups_bot_relay::GroupsReplicateResult>(
        Kind::Method,
        "groups.replicate",
    ),
    rpc::<groups_bot_relay::GroupsRetryParams, groups_bot_relay::GroupsRetryResult>(
        Kind::Method,
        "groups.retry",
    ),
    rpc::<groups_bot_relay::GroupsSendParams, groups_bot_relay::GroupsSendResult>(
        Kind::Method,
        "groups.send",
    ),
    rpc::<groups_bot_relay::GroupsStateParams, groups_bot_relay::GroupsStateResult>(
        Kind::Method,
        "groups.state",
    ),
    rpc::<groups_bot_relay::GroupsStopParams, groups_bot_relay::GroupsStopResult>(
        Kind::Method,
        "groups.stop",
    ),
    rpc::<prompt_voice::ImageAttachParams, prompt_voice::AttachedImageResult>(
        Kind::Method,
        "image.attach",
    ),
    rpc::<prompt_voice::ImageAttachBytesParams, prompt_voice::AttachedImageResult>(
        Kind::Method,
        "image.attach_bytes",
    ),
    rpc::<prompt_voice::ImageDetachParams, prompt_voice::ImageDetachResult>(
        Kind::Method,
        "image.detach",
    ),
    rpc::<
        config_free_tier_control::ImageGenerateParams,
        config_free_tier_control::ImageGenerateResult,
    >(Kind::Method, "image.generate"),
    rpc::<config_free_tier_control::ImageRenderParams, config_free_tier_control::ImageRenderResult>(
        Kind::Method,
        "image.render",
    ),
    rpc::<sessions::LlmOneshotParams, sessions::LlmOneshotResult>(Kind::Method, "llm.oneshot"),
    rpc::<prompt_voice::MediaAttachParams, prompt_voice::AttachedMediaResult>(
        Kind::Method,
        "media.attach",
    ),
    rpc::<prompt_voice::MediaAttachBytesParams, prompt_voice::AttachedMediaResult>(
        Kind::Method,
        "media.attach_bytes",
    ),
    rpc::<
        profiles_vault_complete_foreign_subagents::ModelDisconnectParams,
        profiles_vault_complete_foreign_subagents::ModelDisconnectResult,
    >(Kind::Method, "model.disconnect"),
    rpc::<config_free_tier_control::ModelOptionsParams, config_free_tier_control::ModelOptionsResult>(
        Kind::Method,
        "model.options",
    ),
    rpc::<
        profiles_vault_complete_foreign_subagents::ModelSaveKeyParams,
        profiles_vault_complete_foreign_subagents::ModelSaveKeyResult,
    >(Kind::Method, "model.save_key"),
    rpc::<
        profiles_vault_complete_foreign_subagents::PasteCollapseParams,
        profiles_vault_complete_foreign_subagents::PasteCollapseResult,
    >(Kind::Method, "paste.collapse"),
    rpc::<prompt_voice::PdfAttachParams, prompt_voice::PdfAttachResult>(Kind::Method, "pdf.attach"),
    rpc::<liveness::PingParams, liveness::PingResult>(Kind::Method, "ping"),
    rpc::<
        profiles_vault_complete_foreign_subagents::ProfilesConfigureParams,
        profiles_vault_complete_foreign_subagents::ProfilesConfigureResult,
    >(Kind::Method, "profiles.configure"),
    rpc::<
        profiles_vault_complete_foreign_subagents::ProfilesCreateParams,
        profiles_vault_complete_foreign_subagents::ProfilesCreateResult,
    >(Kind::Method, "profiles.create"),
    rpc::<
        profiles_vault_complete_foreign_subagents::ProfileNameParams,
        profiles_vault_complete_foreign_subagents::ProfilesDescribeResult,
    >(Kind::Method, "profiles.describe"),
    rpc::<
        profiles_vault_complete_foreign_subagents::ProfilesGetAssetParams,
        profiles_vault_complete_foreign_subagents::ProfilesGetAssetResult,
    >(Kind::Method, "profiles.get_asset"),
    rpc::<
        profiles_vault_complete_foreign_subagents::ProfilesListParams,
        profiles_vault_complete_foreign_subagents::ProfilesListResult,
    >(Kind::Method, "profiles.list"),
    rpc::<
        profiles_vault_complete_foreign_subagents::ProfilesSetAssetParams,
        profiles_vault_complete_foreign_subagents::ProfilesSetAssetResult,
    >(Kind::Method, "profiles.set_asset"),
    rpc::<prompt_voice::SideAgentParams, prompt_voice::TaskIdResult>(
        Kind::Method,
        "prompt.background",
    ),
    rpc::<prompt_voice::SideAgentParams, prompt_voice::TaskIdResult>(Kind::Method, "prompt.btw"),
    rpc::<prompt_voice::PromptSubmitParams, prompt_voice::PromptSubmitResult>(
        Kind::Method,
        "prompt.submit",
    ),
    rpc::<provider_auth::ProviderAuthRefreshParams, provider_auth::ProviderAuthRefreshResult>(
        Kind::Method,
        "provider.auth.refresh",
    ),
    rpc::<provider_auth::ProviderAuthStatusParams, provider_auth::ProviderAuthStatusResult>(
        Kind::Method,
        "provider.auth.status",
    ),
    rpc::<prompt_voice::RequestAnswerParams, prompt_voice::RequestAnswerResult>(
        Kind::Method,
        "request.answer",
    ),
    rpc::<sessions::SessionActivateParams, sessions::SessionActivateResult>(
        Kind::Method,
        "session.activate",
    ),
    rpc::<sessions::SessionActiveListParams, sessions::SessionActiveListResult>(
        Kind::Method,
        "session.active_list",
    ),
    rpc::<sessions::SessionArchiveParams, sessions::SessionArchiveResult>(
        Kind::Method,
        "session.archive",
    ),
    rpc::<sessions::SessionBranchParams, sessions::SessionBranchResult>(
        Kind::Method,
        "session.branch",
    ),
    rpc::<sessions::SessionBranchStoredParams, sessions::SessionBranchStoredResult>(
        Kind::Method,
        "session.branch_stored",
    ),
    rpc::<sessions::SessionBranchWholeParams, sessions::SessionBranchWholeResult>(
        Kind::Method,
        "session.branch_whole",
    ),
    rpc::<sessions::SessionCloseParams, sessions::SessionCloseResult>(
        Kind::Method,
        "session.close",
    ),
    rpc::<sessions::SessionCompressParams, sessions::SessionCompressResult>(
        Kind::Method,
        "session.compress",
    ),
    rpc::<sessions::SessionContextBreakdownParams, sessions::SessionContextBreakdownResult>(
        Kind::Method,
        "session.context_breakdown",
    ),
    rpc::<
        config_free_tier_control::SessionControlParams,
        config_free_tier_control::SessionControlResult,
    >(Kind::Method, "session.control"),
    rpc::<
        config_free_tier_control::SessionControlReadParams,
        config_free_tier_control::SessionControlReadResult,
    >(Kind::Method, "session.control.read"),
    rpc::<sessions::SessionCreateParams, sessions::SessionCreateResult>(
        Kind::Method,
        "session.create",
    ),
    rpc::<sessions::SessionCwdSetParams, sessions::SessionCwdSetResult>(
        Kind::Method,
        "session.cwd.set",
    ),
    rpc::<sessions::SessionDeleteParams, sessions::SessionDeleteResult>(
        Kind::Method,
        "session.delete",
    ),
    rpc::<sessions::SessionEventsSinceParams, sessions::SessionEventsSinceResult>(
        Kind::Method,
        "session.events.since",
    ),
    rpc::<sessions::SessionEventsStatsParams, sessions::SessionEventsStatsResult>(
        Kind::Method,
        "session.events.stats",
    ),
    rpc::<
        profiles_vault_complete_foreign_subagents::SessionForeignIdParams,
        profiles_vault_complete_foreign_subagents::SessionForeignImportResult,
    >(Kind::Method, "session.foreign.import"),
    rpc::<
        profiles_vault_complete_foreign_subagents::SessionForeignListParams,
        profiles_vault_complete_foreign_subagents::SessionForeignListResult,
    >(Kind::Method, "session.foreign.list"),
    rpc::<
        profiles_vault_complete_foreign_subagents::SessionForeignIdParams,
        profiles_vault_complete_foreign_subagents::SessionForeignPreviewResult,
    >(Kind::Method, "session.foreign.preview"),
    rpc::<sessions::SessionHistoryParams, sessions::SessionHistoryResult>(
        Kind::Method,
        "session.history",
    ),
    rpc::<sessions::SessionInterruptParams, sessions::SessionInterruptResult>(
        Kind::Method,
        "session.interrupt",
    ),
    rpc::<sessions::SessionListParams, sessions::SessionListResult>(Kind::Method, "session.list"),
    rpc::<sessions::SessionMostRecentParams, sessions::SessionMostRecentResult>(
        Kind::Method,
        "session.most_recent",
    ),
    rpc::<sessions::SessionCorrectionParams, sessions::SessionCorrectionResult>(
        Kind::Method,
        "session.redirect",
    ),
    rpc::<sessions::SessionResumeParams, sessions::SessionResumeResult>(
        Kind::Method,
        "session.resume",
    ),
    rpc::<sessions::SessionSaveParams, sessions::SessionSaveResult>(Kind::Method, "session.save"),
    rpc::<sessions::SessionSetHiddenParams, sessions::SessionSetHiddenResult>(
        Kind::Method,
        "session.set_hidden",
    ),
    rpc::<sessions::SessionStatusParams, sessions::SessionStatusResult>(
        Kind::Method,
        "session.status",
    ),
    rpc::<sessions::SessionCorrectionParams, sessions::SessionCorrectionResult>(
        Kind::Method,
        "session.steer",
    ),
    rpc::<sessions::SessionTitleParams, sessions::SessionTitleResult>(
        Kind::Method,
        "session.title",
    ),
    rpc::<sessions::SessionUndoParams, sessions::SessionUndoResult>(Kind::Method, "session.undo"),
    rpc::<sessions::SessionUsageParams, sessions::SessionUsageResult>(
        Kind::Method,
        "session.usage",
    ),
    rpc::<sessions::SessionWorkspaceMoveParams, sessions::SessionWorkspaceMoveResult>(
        Kind::Method,
        "session.workspace.move",
    ),
    rpc::<sessions::SpawnTreeListParams, sessions::SpawnTreeListResult>(
        Kind::Method,
        "spawn_tree.list",
    ),
    rpc::<sessions::SpawnTreeLoadParams, sessions::SpawnTreeLoadResult>(
        Kind::Method,
        "spawn_tree.load",
    ),
    rpc::<sessions::SpawnTreeSaveParams, sessions::SpawnTreeSaveResult>(
        Kind::Method,
        "spawn_tree.save",
    ),
    rpc::<
        profiles_vault_complete_foreign_subagents::SubagentIdParams,
        profiles_vault_complete_foreign_subagents::SubagentInterruptResult,
    >(Kind::Method, "subagent.interrupt"),
    rpc::<common::SessionParams, profiles_vault_complete_foreign_subagents::SubagentListResult>(
        Kind::Method,
        "subagent.list",
    ),
    rpc::<common::ProfileParams, profiles_vault_complete_foreign_subagents::SubagentRosterResult>(
        Kind::Method,
        "subagent.roster",
    ),
    rpc::<
        profiles_vault_complete_foreign_subagents::SubagentIdParams,
        profiles_vault_complete_foreign_subagents::SubagentTailResult,
    >(Kind::Method, "subagent.tail"),
    rpc::<
        config_free_tier_control::VerificationStatusParams,
        config_free_tier_control::VerificationStatusResult,
    >(Kind::Method, "verification.status"),
    rpc::<canonical::A2aForwardParams, canonical::A2aForwardResult>(Kind::Canonical, "a2a.forward"),
    rpc::<canonical_sessions::CanonicalApprovalParams, canonical::PromptResponseResult>(
        Kind::Canonical,
        "approval.respond",
    ),
    rpc::<
        canonical_projections::CanonicalBotCancelParams,
        canonical_projections::CanonicalBotCancelResult,
    >(Kind::Canonical, "bot_relay.cancel"),
    rpc::<canonical_projections::CanonicalBotDeliverParams, groups_bot_relay::BotRelayDeliverResult>(
        Kind::Canonical,
        "bot_relay.deliver",
    ),
    rpc::<canonical_projections::CanonicalBotDeliverParams, groups_bot_relay::BotRelayDeliverResult>(
        Kind::Canonical,
        "bot_relay.settle",
    ),
    rpc::<prompt_voice::ClarifyLockParams, prompt_voice::ClarifyLockResult>(
        Kind::Canonical,
        "clarify.lock",
    ),
    rpc::<canonical::ClarifyRespondParams, canonical::PromptResponseResult>(
        Kind::Canonical,
        "clarify.respond",
    ),
    rpc::<canonical_hello::ClientHelloParams, canonical_hello::SessionResumedResult>(
        Kind::Canonical,
        "client.hello",
    ),
    rpc::<canonical::CommandObserveParams, canonical::CommandObserveResult>(
        Kind::Canonical,
        "command.observe",
    ),
    rpc::<config_free_tier_control::ConfigGetParams, canonical_projections::CanonicalConfigGetResult>(
        Kind::Canonical,
        "config.get",
    ),
    rpc::<canonical_projections::CanonicalConfigSetParams, config_free_tier_control::ConfigSetResult>(
        Kind::Canonical,
        "config.set",
    ),
    rpc::<canonical::CronAdmissionParams, canonical::CronCancelResult>(
        Kind::Canonical,
        "cron.cancel",
    ),
    rpc::<canonical::CronRunParams, canonical::CronStatusResult>(Kind::Canonical, "cron.recover"),
    rpc::<canonical::CronAdmissionParams, canonical::CronStatusResult>(
        Kind::Canonical,
        "cron.status",
    ),
    rpc::<canonical::CronRunParams, canonical::CronSubmitResult>(Kind::Canonical, "cron.submit"),
    rpc::<canonical_projections::CanonicalRoomApproveParams, groups_bot_relay::GroupsApproveResult>(
        Kind::Canonical,
        "groups.approve",
    ),
    rpc::<canonical::GroupsAttachmentDownloadParams, canonical::RoomAttachmentBytes>(
        Kind::Canonical,
        "groups.attachment.download",
    ),
    rpc::<canonical::GroupsAttachmentUploadParams, canonical::RoomAttachment>(
        Kind::Canonical,
        "groups.attachment.upload",
    ),
    rpc::<canonical_projections::CanonicalRoomCreateParams, groups_bot_relay::GroupsCreateResult>(
        Kind::Canonical,
        "groups.create",
    ),
    rpc::<canonical::GroupsDiscardParams, canonical::GroupsDiscardResult>(
        Kind::Canonical,
        "groups.discard",
    ),
    rpc::<groups_bot_relay::GroupsListParams, canonical::GroupsListAllResult>(
        Kind::Canonical,
        "groups.list_all",
    ),
    rpc::<canonical::CanonicalGroupsPeerInviteParams, groups_bot_relay::GroupsPeerInviteResult>(
        Kind::Canonical,
        "groups.peer.invite",
    ),
    rpc::<groups_bot_relay::GroupsPeerReachableParams, groups_bot_relay::GroupsPeerReachableResult>(
        Kind::Canonical,
        "groups.peer.reachable",
    ),
    rpc::<canonical::CanonicalGroupsPeerRegisterParams, groups_bot_relay::GroupsPeerRegisterResult>(
        Kind::Canonical,
        "groups.peer.register",
    ),
    rpc::<canonical::CanonicalGroupsPeerRevokeParams, groups_bot_relay::GroupsPeerRevokeResult>(
        Kind::Canonical,
        "groups.peer.revoke",
    ),
    rpc::<groups_bot_relay::GroupsPeerSeatParams, groups_bot_relay::GroupsPeerRegisterResult>(
        Kind::Canonical,
        "groups.peer.seat",
    ),
    rpc::<canonical_projections::CanonicalRoomAttemptParams, groups_bot_relay::GroupsRetryResult>(
        Kind::Canonical,
        "groups.retry",
    ),
    rpc::<prompt_voice::ImageAttachBytesParams, canonical_projections::CanonicalAttachedImageResult>(
        Kind::Canonical,
        "image.attach_bytes",
    ),
    rpc::<canonical::InboxListParams, canonical::InboxListResult>(Kind::Canonical, "inbox.list"),
    rpc::<canonical::InboxReadParams, canonical::InboxReadResult>(Kind::Canonical, "inbox.read"),
    rpc::<canonical::KanbanRunParams, canonical::KanbanRunResult>(Kind::Canonical, "kanban.run"),
    rpc::<
        canonical_projections::CanonicalProfilesParams,
        canonical_projections::CanonicalProfilesResult,
    >(Kind::Canonical, "profiles.list"),
    rpc::<canonical::PromptCancelParams, canonical::AdmissionStatus>(
        Kind::Canonical,
        "prompt.cancel",
    ),
    rpc::<canonical::PromptHistoryAddParams, canonical::PromptHistoryAddResult>(
        Kind::Canonical,
        "prompt.history.add",
    ),
    rpc::<common::ProfileParams, canonical::PromptHistoryListResult>(
        Kind::Canonical,
        "prompt.history.list",
    ),
    rpc::<canonical::PromptReceiptParams, canonical::PromptReceiptResult>(
        Kind::Canonical,
        "prompt.receipt",
    ),
    rpc::<canonical::PromptResolveUnknownParams, canonical::PromptRecheckDetachedHoldResult>(
        Kind::Canonical,
        "prompt.recheck_detached_hold",
    ),
    rpc::<canonical_sessions::CanonicalReplaceQueuedParams, canonical::AdmissionStatus>(
        Kind::Canonical,
        "prompt.replace_queued",
    ),
    rpc::<canonical::PromptResolveUnknownParams, canonical::AdmissionStatus>(
        Kind::Canonical,
        "prompt.resolve_unknown",
    ),
    rpc::<canonical_sessions::CanonicalSessionParams, canonical_sessions::CanonicalSessionHandle>(
        Kind::Canonical,
        "prompt.resume_queue",
    ),
    rpc::<canonical_sessions::CanonicalSteerQueuedParams, canonical::AdmissionStatus>(
        Kind::Canonical,
        "prompt.send_queued_next",
    ),
    rpc::<canonical_sessions::CanonicalSteerQueuedParams, canonical::AdmissionStatus>(
        Kind::Canonical,
        "prompt.steer_queued",
    ),
    rpc::<canonical_sessions::CanonicalSubmitParams, canonical_sessions::CanonicalSubmitResult>(
        Kind::Canonical,
        "prompt.submit",
    ),
    rpc::<canonical::RollbackFileHistoryParams, canonical::RollbackFileHistoryResult>(
        Kind::Canonical,
        "rollback.file_history",
    ),
    rpc::<canonical::RollbackFileRestoreParams, canonical::RollbackFileRestoreResult>(
        Kind::Canonical,
        "rollback.file_restore",
    ),
    rpc::<canonical::RollbackSessionDiffParams, canonical::RollbackSessionDiffResult>(
        Kind::Canonical,
        "rollback.session_diff",
    ),
    rpc::<canonical::RuntimeDescribeParams, canonical::RuntimeDescribeResult>(
        Kind::Canonical,
        "runtime.describe",
    ),
    rpc::<canonical::SessionAccountUsageParams, canonical::SessionAccountUsage>(
        Kind::Canonical,
        "session.account_usage",
    ),
    rpc::<canonical::SessionAutomationParams, canonical::SessionAutomationResult>(
        Kind::Canonical,
        "session.automation",
    ),
    rpc::<canonical_sessions::CanonicalCreateParams, canonical_sessions::CanonicalSnapshot>(
        Kind::Canonical,
        "session.create",
    ),
    rpc::<canonical::SessionDetachParams, canonical::SessionDetachResult>(
        Kind::Canonical,
        "session.detach",
    ),
    rpc::<canonical_sessions::CanonicalEventsParams, canonical_sessions::CanonicalEventsResult>(
        Kind::Canonical,
        "session.events.since",
    ),
    rpc::<canonical::SessionExportParams, canonical::SessionExportResult>(
        Kind::Canonical,
        "session.export",
    ),
    rpc::<canonical::CanonicalSessionInfoParams, canonical::CanonicalSessionInfo>(
        Kind::Canonical,
        "session.info",
    ),
    rpc::<canonical_sessions::CanonicalInterruptParams, canonical_sessions::CanonicalInterruptResult>(
        Kind::Canonical,
        "session.interrupt",
    ),
    rpc::<canonical_sessions::CanonicalListParams, canonical_sessions::CanonicalListResult>(
        Kind::Canonical,
        "session.list",
    ),
    rpc::<canonical::SessionMutateParams, canonical::SessionMutateResult>(
        Kind::Canonical,
        "session.mutate",
    ),
    rpc::<canonical::SessionPruneParams, canonical::SessionPruneResult>(
        Kind::Canonical,
        "session.prune",
    ),
    rpc::<
        canonical_sessions::CanonicalCorrectionParams,
        canonical_sessions::CanonicalCorrectionResult,
    >(Kind::Canonical, "session.redirect"),
    rpc::<canonical_sessions::CanonicalResumeParams, canonical_sessions::CanonicalSnapshot>(
        Kind::Canonical,
        "session.resume",
    ),
    rpc::<canonical::SessionStatsParams, canonical::SessionStats>(Kind::Canonical, "session.stats"),
    rpc::<
        canonical_sessions::CanonicalCorrectionParams,
        canonical_sessions::CanonicalCorrectionResult,
    >(Kind::Canonical, "session.steer"),
    rpc::<
        canonical_stored_reads::StoredTranscriptParams,
        canonical_stored_reads::StoredTranscriptResult,
    >(Kind::Canonical, "session.transcript"),
    rpc::<canonical_sessions::CanonicalSessionParams, canonical_sessions::SessionWorktreesResult>(
        Kind::Canonical,
        "session.worktrees",
    ),
    rpc::<canonical::WorkerScopeParams, canonical::WorkerAdoption>(Kind::Canonical, "worker.adopt"),
    rpc::<canonical::WorkerPersistParams, canonical::WorkerPersistResult>(
        Kind::Canonical,
        "worker.persist",
    ),
    rpc::<canonical::WorkerRegisterParams, canonical::WorkerExecution>(
        Kind::Canonical,
        "worker.register",
    ),
    incoming::<canonical::PluginRpcParams>(Kind::Namespace, "plugin.{plugin_id}.{name}"),
    rpc::<server_requests::ApprovalRequestParams, server_requests::ApprovalResult>(
        Kind::ServerRequest,
        "approval",
    ),
    rpc::<server_requests::ClarifyRequestParams, server_requests::ClarifyResult>(
        Kind::ServerRequest,
        "clarify",
    ),
    rpc::<server_requests::PluginRequestParams, server_requests::PluginRequestResult>(
        Kind::ServerRequest,
        "plugin.request",
    ),
    rpc::<server_requests::SecretRequestParams, server_requests::ValueResult>(
        Kind::ServerRequest,
        "secret",
    ),
    rpc::<server_requests::SudoRequestParams, server_requests::ValueResult>(
        Kind::ServerRequest,
        "sudo",
    ),
    incoming::<events::AgentPrintPayload>(Kind::Event, "agent.print"),
    incoming::<events::ApprovalCancelledPayload>(Kind::Event, "approval.cancelled"),
    incoming::<events::SideAgentCompletePayload>(Kind::Event, "background.complete"),
    incoming::<events::ChangeSignalPayload>(Kind::Event, "bot_relay.outbox.pending"),
    incoming::<events::BrowserProgressPayload>(Kind::Event, "browser.progress"),
    incoming::<events::SideAgentCompletePayload>(Kind::Event, "btw.complete"),
    incoming::<connectors_operation::ConnectionRequestPayload>(Kind::Event, "connection.request"),
    incoming::<connectors_operation::ConnectionUpdatePayload>(Kind::Event, "connection.update"),
    incoming::<events::ChangeSignalPayload>(Kind::Event, "cron.changed"),
    incoming::<events::ErrorPayload>(Kind::Event, "error"),
    incoming::<events::GatewayReadyPayload>(Kind::Event, "gateway.ready"),
    incoming::<events::GroupsChangedPayload>(Kind::Event, "groups.changed"),
    incoming::<events::MessageCompletePayload>(Kind::Event, "message.complete"),
    incoming::<events::MessageDeltaPayload>(Kind::Event, "message.delta"),
    incoming::<events::MessageInterimPayload>(Kind::Event, "message.interim"),
    incoming::<events::MessageReactionPayload>(Kind::Event, "message.reaction"),
    incoming::<events::MessageStartPayload>(Kind::Event, "message.start"),
    incoming::<events::MoaAggregatingPayload>(Kind::Event, "moa.aggregating"),
    incoming::<events::MoaPhasePayload>(Kind::Event, "moa.phase"),
    incoming::<events::MoaProgressPayload>(Kind::Event, "moa.progress"),
    incoming::<events::MoaReferencePayload>(Kind::Event, "moa.reference"),
    incoming::<events::ChangeSignalPayload>(Kind::Event, "model_catalog.changed"),
    incoming::<events::NoticePayload>(Kind::Event, "notice"),
    incoming::<events::NotificationClearPayload>(Kind::Event, "notification.clear"),
    incoming::<events::NotificationShowPayload>(Kind::Event, "notification.show"),
    incoming::<events::ChangeSignalPayload>(Kind::Event, "pairing.changed"),
    incoming::<events::ChangeSignalPayload>(Kind::Event, "platforms.changed"),
    incoming::<events::PluginCardPayload>(Kind::Event, "plugin.card"),
    incoming::<events::ProjectsChangedPayload>(Kind::Event, "projects.changed"),
    incoming::<events::PromptSuggestionPayload>(Kind::Event, "prompt.suggestion"),
    incoming::<provider_auth::ProviderAuthChangedPayload>(Kind::Event, "provider.auth.changed"),
    incoming::<events::ReactionPayload>(Kind::Event, "reaction"),
    incoming::<events::StreamDeltaPayload>(Kind::Event, "reasoning.available"),
    incoming::<events::StreamDeltaPayload>(Kind::Event, "reasoning.delta"),
    incoming::<server_requests::RequestCancelPayload>(Kind::Event, "request.cancel"),
    incoming::<events::ReviewSummaryPayload>(Kind::Event, "review.summary"),
    incoming::<events::SessionControlUpdatePayload>(Kind::Event, "session.control.update"),
    incoming::<common::SessionLiveInfo>(Kind::Event, "session.info"),
    incoming::<events::SessionReclaimedPayload>(Kind::Event, "session.reclaimed"),
    incoming::<events::SessionResumeProgressPayload>(Kind::Event, "session.resume_progress"),
    incoming::<events::SessionTitlePayload>(Kind::Event, "session.title"),
    incoming::<events::SessionUsagePayload>(Kind::Event, "session.usage"),
    incoming::<events::SessionsChangedPayload>(Kind::Event, "sessions.changed"),
    incoming::<events::ChangeSignalPayload>(Kind::Event, "skills.changed"),
    incoming::<events::SkinPayload>(Kind::Event, "skin.changed"),
    incoming::<events::StatusUpdatePayload>(Kind::Event, "status.update"),
    incoming::<events::SubagentEventPayload>(Kind::Event, "subagent.complete"),
    incoming::<events::SubagentEventPayload>(Kind::Event, "subagent.progress"),
    incoming::<events::SubagentEventPayload>(Kind::Event, "subagent.spawn_requested"),
    incoming::<events::SubagentEventPayload>(Kind::Event, "subagent.start"),
    incoming::<events::SubagentEventPayload>(Kind::Event, "subagent.thinking"),
    incoming::<events::SubagentEventPayload>(Kind::Event, "subagent.tool"),
    incoming::<events::StreamDeltaPayload>(Kind::Event, "thinking.delta"),
    incoming::<events::TipShowPayload>(Kind::Event, "tip.show"),
    incoming::<events::TodoUpdatedPayload>(Kind::Event, "todo.updated"),
    incoming::<events::ToolCompletePayload>(Kind::Event, "tool.complete"),
    incoming::<events::ToolGeneratingPayload>(Kind::Event, "tool.generating"),
    incoming::<events::ToolOutputRiskPayload>(Kind::Event, "tool.output_risk"),
    incoming::<events::ToolProgressPayload>(Kind::Event, "tool.progress"),
    incoming::<events::ToolStartPayload>(Kind::Event, "tool.start"),
];

/// Describe supported wire formats without granting access to any operation.
pub fn openrpc() -> Value {
    use serde_json::json;
    let mut defs = serde_json::Map::new();
    let mut doc = json!({"openrpc":"1.3.2","info":{"title":"Amateras gateway","version":"1"},"methods":[],"x-canonical-methods":[],"x-canonical-namespaces":[],"x-notifications":[],"x-server-requests":[]});
    for c in CONTRACTS {
        let section = match c.kind {
            Kind::Method => "methods",
            Kind::Canonical => "x-canonical-methods",
            Kind::Namespace => "x-canonical-namespaces",
            Kind::Event => "x-notifications",
            Kind::ServerRequest => "x-server-requests",
        };
        let input = if c.kind == Kind::Event {
            "payload"
        } else {
            "params"
        };
        let mut method =
            json!({"name":c.name,"params":[{"name":input,"schema":c.input.reference(&mut defs)}]});
        if let Some(output) = c.output {
            method["result"] = json!({"name":"result","schema":output.reference(&mut defs)})
        }
        if c.kind == Kind::Namespace {
            method["x-prefix"] = json!("plugin.");
            method["x-capability"] = json!(PLUGIN_CAPABILITY);
            method["result"] = json!({"name":"result","schema":{}})
        }
        doc[section]
            .as_array_mut()
            .expect("fixed section")
            .push(method);
    }
    doc["components"] = json!({"schemas":defs});
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{base::Checked, canonical_sessions::wire::CanonicalSubmitParams};
    use serde_json::json;

    #[test]
    fn every_transport_has_unique_names_and_complete_pairs() {
        for (kind, count) in [
            (Kind::Method, 188),
            (Kind::Canonical, 68),
            (Kind::Namespace, 1),
            (Kind::ServerRequest, 5),
            (Kind::Event, 60),
        ] {
            let names: Vec<_> = CONTRACTS
                .iter()
                .filter(|c| c.kind == kind)
                .map(|c| {
                    assert_eq!(
                        c.output.is_some(),
                        !matches!(kind, Kind::Namespace | Kind::Event)
                    );
                    c.name
                })
                .collect();
            assert_eq!(names.len(), count);
            assert_eq!(
                compare_names(kind, names),
                NameDifferences {
                    missing: vec![],
                    orphaned: vec![],
                    duplicates: vec![]
                }
            );
        }
        let diff = compare_names(Kind::ServerRequest, ["approval", "approval", "extra"]);
        assert_eq!(diff.missing, ["extra"]);
        assert_eq!(diff.duplicates, ["approval"]);
        assert!(diff.orphaned.contains(&"clarify"));
        assert_eq!(
            v1("session.create").unwrap().input.name,
            "CanonicalCreateParams"
        );
        assert_eq!(
            lookup(Kind::Method, "session.create").unwrap().input.name,
            "SessionCreateParams"
        );
        let path = v1("complete.path").unwrap();
        assert!(path
            .check_input(&serde_json::json!({"word":"@file:src/","session_id":"s","cwd":"."}))
            .is_ok());
        assert!(path.check_input(&serde_json::json!({"word":1})).is_err());
        assert!(path.check_output(&serde_json::json!({"items":[{"text":"@file:src/main.rs","display":"main.rs","meta":""}]})).is_ok());
        assert!(path
            .check_output(&serde_json::json!({"items":[{"display":"no text"}]}))
            .is_err());
        assert_eq!(v1("ping").unwrap().kind, Kind::Method);
        assert_eq!(v1("plugin.test.run").unwrap().kind, Kind::Namespace);
        assert!(v1("plugin..run").is_none());
        assert!(v1("plugin.test.").is_none());
        for name in [
            "billing.charge",
            "shared_metrics.set",
            "vault.unlock",
            "voice.record",
            "wake.start",
            "pet.select",
        ] {
            assert!(v1(name).is_none());
        }
    }

    #[test]
    fn dispatch_keeps_domain_failures_in_handlers() {
        let classic = lookup(Kind::Method, "prompt.submit").unwrap();
        assert!(classic.param_problems(&json!({})).is_empty());
        assert!(classic.check_input(&json!({})).is_err());
        let shared = v1("prompt.submit").unwrap();
        let params = json!({"text":false,"attachments":[{"mime":"text/plain","wrong_key":"a"}]});
        let errors = shared.param_problems(&params);
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].path, "text");
        assert_eq!(errors[1].path, "attachments.0.wrong_key");
        let exclusive = v1("prompt.cancel").unwrap();
        assert_eq!(
            exclusive.param_problems(&json!({}))[0].problem,
            Problem::Missing
        );
        assert!(exclusive
            .param_problems(&json!({"session_id":false}))
            .is_empty());
        assert!(exclusive.check_input(&json!({"session_id":false})).is_err());
        assert_eq!(
            exclusive.param_problems(&json!({"session_id":"s","bad":1}))[0].path,
            "bad"
        );
    }

    #[test]
    fn typed_payload_preserves_null_and_absence() {
        let value = json!({"session_id":"s","text":"日本語","submission_id":null});
        let checked: Checked<CanonicalSubmitParams> =
            serde_json::from_value(value.clone()).unwrap();
        assert!(checked.value().get("input_id").is_none());
        assert_eq!(serde_json::to_value(checked).unwrap(), value);
        assert!(
            Checked::<CanonicalSubmitParams>::parse(json!({"session_id":"s","text":null})).is_err()
        );
        let delta = lookup(Kind::Event, "message.delta").unwrap();
        assert!(delta.check_input(&json!({"text":"日本語"})).is_ok());
        assert!(delta.check_input(&json!({"text":"x","typo":0})).is_err());
        assert!(delta.check_input(&json!({"delta":"x"})).is_err());
    }

    #[test]
    fn limits_and_shared_context_are_validated_recursively() {
        let hello = v1("client.hello").unwrap();
        let mut positions = serde_json::Map::new();
        for i in 0..256 {
            positions.insert(i.to_string(), json!(i));
        }
        assert!(hello.check_input(&json!({"watermarks":positions})).is_ok());
        positions.insert("extra".into(), json!(0));
        assert!(hello.check_input(&json!({"watermarks":positions})).is_err());
        assert!(hello
            .check_input(&json!({"replay_budget_bytes":-1}))
            .is_err());
        let activity = v1("client.activity").unwrap();
        for (len, count, ok) in [
            (256, 16, true),
            (257, 1, false),
            (0, 1, false),
            (1, 17, false),
        ] {
            let params =
                json!({"sessions":vec!["字".repeat(len);count],"idle_seconds":0.1,"basis":"page"});
            assert_eq!(activity.check_input(&params).is_ok(), ok);
        }
        let drain = v1("bot_relay.outbox.drain").unwrap();
        assert!(drain
            .check_input(&json!({"desktop":"a".repeat(32)}))
            .is_ok());
        assert!(drain
            .check_input(&json!({"desktop":"A".repeat(32)}))
            .is_err());
    }

    #[test]
    fn approval_and_delivery_enforce_cross_field_constraints() {
        let approval = lookup(Kind::ServerRequest, "approval").unwrap();
        for (kind, key) in [("access", "path"), ("network", "host")] {
            let mut req = json!({"kind":kind,"session_id":"s","request_id":"r","tool_context":{}});
            req[key] = json!("  ");
            assert_eq!(approval.check_input(&req).unwrap_err().path, key);
            req[key] = json!("local");
            assert!(approval.check_input(&req).is_ok());
        }
        assert!(approval.check_output(&json!({"choice":"deny"})).is_ok());
        assert!(approval.check_output(&json!({"choice":"yes"})).is_err());
        let relay = v1("bot_relay.deliver").unwrap();
        let mut result = json!({"status":"failed","delivery_id":"d","profile_home":"p","session_id":"s","message":"m","refused":true});
        assert!(relay.check_output(&result).is_ok());
        result["admission_id"] = json!("a");
        assert!(relay.check_output(&result).is_err());
        result["refused"] = Value::Null;
        assert!(relay.check_output(&result).is_ok());
    }
}
