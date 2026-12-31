//! Contracts for hosted rooms. Each write is one transaction. Placement chooses the
//! profile store or the installation-wide shared store, not a network service.
use crate::persistence::{
    authority::vocabulary::OwnerRule,
    core::{errors::PersistenceError, identity::JsonValue},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    time::{SystemTime, UNIX_EPOCH},
};
pub type Object = serde_json::Map<String, JsonValue>;
pub type TaskSummary = (BTreeMap<String, i64>, Vec<Object>);
pub type AttachmentCommit = (Vec<Object>, Vec<String>);
pub type RoomResult<T> = Result<T, HostedRoomError>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum HostedPlacement {
    Profile,
    Shared,
}
impl HostedPlacement {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Shared => "shared",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum TaskStatus {
    Queued,
    Running,
    Settled,
    Failed,
    Cancelled,
    Indeterminate,
    Deferred,
    Stopping,
}
impl TaskStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Settled => "settled",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Indeterminate => "indeterminate",
            Self::Deferred => "deferred",
            Self::Stopping => "stopping",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum TerminalStatus {
    Settled,
    Failed,
}
impl TerminalStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Settled => "settled",
            Self::Failed => "failed",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomErrorKind {
    HostedRoomError,
    HostedRoomRefusal,
    RoomNotFoundError,
    RoomHistoryExpiredError,
    RoomConflictError,
    RoomHeldGrantsPendingError,
    RoomStopPendingError,
    OwedRevokesFullError,
    RoomProbeUnavailableError,
    EventConflictError,
    RoomMembershipBusyError,
    RoomMembershipConflictError,
    RoomMembershipIdentityError,
    RoomMembershipLeadError,
    RoomMembershipPeerError,
    EventCursorConflictError,
    EventAttachmentConflictError,
    AuthorityConflictError,
    AuthoritySupersededError,
    ReplicaError,
    ReplicaGapError,
    ReplicaEpochRegressionError,
    AuthorityHistoryError,
    DriverStateError,
    DriverValidationError,
    RoomUnavailableError,
    LeaseHeldError,
    StaleLeaseError,
    TaskConflictError,
    StaleTaskError,
    InvalidTaskTransitionError,
    PolicyProjectionError,
    AttachmentError,
    AttachmentNotFoundError,
    AttachmentConflictError,
    AttachmentQuotaError,
    AttachmentIntegrityError,
}
impl RoomErrorKind {
    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::RoomHistoryExpiredError => Some("room_history_expired"),
            Self::RoomHeldGrantsPendingError => Some("room_disbanding_retry"),
            Self::RoomStopPendingError => Some("room_stop_pending"),
            Self::RoomMembershipBusyError => Some("room_membership_busy"),
            Self::RoomMembershipConflictError => Some("room_membership_conflict"),
            Self::RoomMembershipIdentityError => Some("room_membership_identity"),
            Self::RoomMembershipLeadError => Some("room_membership_lead"),
            Self::RoomMembershipPeerError => Some("room_membership_peer"),
            Self::AuthorityConflictError => Some("authority_conflict"),
            Self::AuthoritySupersededError => Some("authority_conflict"),
            _ => None,
        }
    }
}
/// Stable identity for one admitted room turn, each field checked and stripped.
#[derive(Clone, PartialEq, Debug)]
pub struct HostedTaskIdentity {
    room_id: String,
    task_id: String,
    thread_id: String,
    turn_id: String,
}
/// The owner claim `create_room` runs first in its transaction: the authority epoch, the claiming
/// actor and the owner rule a stored owner is read by.
#[derive(Clone, PartialEq, Debug)]
pub struct HostedOwnerClaim {
    pub epoch: i64,
    pub actor: String,
    pub rule: Option<OwnerRule>,
}
/// The hosted member check `admit(hosted=)` and `member_authorized` run inside their transaction;
/// `home_current` is the gateway's answer for the member's home, read before the call.
#[derive(Clone, PartialEq, Debug)]
pub struct HostedMemberGuard {
    pub room_id: String,
    pub owner: String,
    pub gateway_id: String,
    pub authority_epoch: i64,
    pub member_id: String,
    pub profile: String,
    pub home_current: bool,
    pub task: Option<HostedTaskIdentity>,
    pub generation: Option<i64>,
}
/// One `hosted_room_links` row, built by the gateway's `StoredRoomLink.as_record()`; `grant` is a
/// secret and stays out of `repr`.
#[derive(Clone, PartialEq)]
pub struct RoomLinkRecord {
    pub room_id: String,
    pub member_id: String,
    pub target_url: String,
    pub target_profile: String,
    pub grant: String,
    pub catalog_json: String,
    pub cancellation_scope_id: String,
    pub trace_id: String,
    pub transport_security: String,
    pub status: String,
    pub updated_at: f64,
    pub connection_id: String,
}
/// The claim keys read from a decoded room grant, coerced by the caller.
#[derive(Clone, PartialEq, Debug)]
pub struct RoomGrantClaims {
    pub room_id: String,
    pub home_install_id: String,
    pub authority_gateway_id: String,
    pub authority_epoch: i64,
    pub member_id: String,
    pub target_install_id: String,
    pub target_profile: String,
    pub issued_at: f64,
}
/// The nine identity columns of a remote-run receipt.
#[derive(Clone, PartialEq, Debug)]
pub struct RemoteRunIdentity {
    pub room_id: String,
    pub home_install_id: String,
    pub authority_gateway_id: String,
    pub authority_epoch: i64,
    pub member_id: String,
    pub target_install_id: String,
    pub target_profile: String,
    pub task_id: String,
    pub execution_generation: i64,
}
/// One logical peer task attempt bound to its remote run handle: the identity columns plus
/// `run_id` and `session_id`.
#[derive(Clone, PartialEq, Debug)]
pub struct RemoteRunReceipt {
    pub room_id: String,
    pub home_install_id: String,
    pub authority_gateway_id: String,
    pub authority_epoch: i64,
    pub member_id: String,
    pub target_install_id: String,
    pub target_profile: String,
    pub task_id: String,
    pub execution_generation: i64,
    pub run_id: String,
    pub session_id: String,
}
/// A validated replication page: the page authority, its events as received, and `latest_seq` when
/// the page carries a non-bool int.
#[derive(Clone, PartialEq, Debug)]
pub struct ReplicaPage {
    pub authority_gateway_id: String,
    pub authority_epoch: i64,
    pub events: Vec<Object>,
    pub latest_seq: Option<i64>,
}
/// A fenced room-driver lease held by one gateway process incarnation.
#[derive(Clone, PartialEq, Debug)]
pub struct DriverLease {
    pub room_id: String,
    pub gateway_id: String,
    pub authority_epoch: i64,
    pub process_generation: String,
    pub lease_generation: i64,
    pub expires_at: f64,
    pub reclaimed: bool,
}
/// The exact running generation authorized to settle one task.
#[derive(Clone, PartialEq, Debug)]
pub struct TaskAttempt {
    pub identity: HostedTaskIdentity,
    pub lease: DriverLease,
    pub execution_generation: i64,
    pub cancel_generation: i64,
}
/// The outcome of `release_lease`.
#[derive(Clone, PartialEq, Debug)]
pub struct LeaseRelease {
    pub lease: DriverLease,
    pub idempotent: bool,
}
/// The queued and indeterminate task identities `recover_room` reads, in task order.
#[derive(Clone, PartialEq, Debug)]
pub struct RoomRecovery {
    pub queued: Vec<HostedTaskIdentity>,
    pub indeterminate: Vec<HostedTaskIdentity>,
}
/// What one live room's log and status read from its store, for a change signature: `next_seq`
/// moves on every append and `revision` on a rename, membership or authority edit; `tasks` holds
/// `(task_id, status, execution_generation, cancel_generation)` of the tasks in the asked
/// statuses, sorted, so a Retry that keeps its status still moves it.
#[derive(Clone, PartialEq, Debug, Eq, PartialOrd, Ord)]
pub struct RoomChangeRows {
    pub next_seq: i64,
    pub revision: i64,
    pub tasks: Vec<(String, String, i64, i64)>,
}
/// Bounded active policy input at one durable room-log cursor; watermark keys are `(thread_id,
/// member_id)`.
#[derive(Clone, PartialEq, Debug)]
pub struct PolicySnapshot {
    pub through_seq: i64,
    pub stopped_through_seq: i64,
    pub events: Vec<Object>,
    pub watermarks: BTreeMap<(String, String), i64>,
}
/// Verified canonical bytes plus safe attachment metadata.
#[derive(Clone, PartialEq, Debug)]
pub struct AttachmentData {
    pub attachment: Object,
    pub data: Vec<u8>,
}
/// One room for the install snapshot's group chat counts: `active_since` is a `message.user` event
/// and `created_since` the room's creation at or after the asked time; `linked` is a member served
/// by another gateway.
#[derive(Clone, PartialEq, Debug)]
pub struct GroupChatRoom {
    pub room_id: String,
    pub disbanded: bool,
    pub active_since: bool,
    pub created_since: bool,
    pub linked: bool,
}
/// The rooms one store drives and the ids of disbanded rooms it already pruned.
#[derive(Clone, PartialEq, Debug)]
pub struct GroupChatRooms {
    pub rooms: Vec<GroupChatRoom>,
    pub retired_ids: BTreeSet<String>,
}
pub struct CreateRoomRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub name: &'a str,
    pub members: &'a [Object],
    pub authority_gateway_id: &'a str,
    pub owner: Option<&'a HostedOwnerClaim>,
    pub now: Option<f64>,
}
pub struct ReplaceMembersRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub event_id: &'a str,
    pub members: &'a [Object],
    pub expected_revision: i64,
    pub expected_latest_seq: i64,
    pub authority_gateway_id: &'a str,
    pub authority_epoch: i64,
    pub ready: bool,
}
pub struct AppendEventRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub event_id: &'a str,
    pub kind: &'a str,
    pub actor: &'a BTreeMap<String, String>,
    pub payload: &'a Object,
    pub authority_gateway_id: &'a str,
    pub authority_epoch: i64,
    pub expected_latest_seq: Option<i64>,
    pub control_reserve: bool,
    pub now: Option<f64>,
}
pub struct SaveRoomSettingsRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub event_id: &'a str,
    pub purpose: &'a str,
    pub notes: &'a str,
    pub routing: Option<&'a str>,
    pub lead_member_id: Option<&'a str>,
    pub seated_member_ids: &'a [String],
    pub authority_gateway_id: &'a str,
    pub authority_epoch: i64,
    pub now: Option<f64>,
}
pub struct ClaimAuthorityRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub expected_gateway_id: &'a str,
    pub expected_epoch: i64,
    pub new_gateway_id: &'a str,
    pub event_id: &'a str,
    pub now: Option<f64>,
}
pub trait HostedRoomRepository {
    /// One read of the bound profile's store: the epoch fence (`FenceStale`), then
    /// the stored owner must belong to `actor` under `owner` (`session_rules.legacy_local.same_owner`;
    /// without a rule only the equal stamp), else `AuthorityRefusal('permission_denied')`.
    fn claim_owner(
        &self,
        epoch: i64,
        room_id: &str,
        actor: &str,
        owner: Option<&OwnerRule>,
    ) -> RoomResult<()>;
    /// Create a room, or return the identical existing room idempotently, in one write.
    fn create_room(&self, request: CreateRoomRequest<'_>) -> RoomResult<Object>;
    /// The epoch fence on the bound profile's store, then insert-if-absent of the caller-encoded
    /// `binding` for `session_id`; a different stored text (byte-exact) refuses
    /// `AuthorityRefusal('permission_denied')` and an identical one is a no-op that takes no write
    /// transaction.
    fn bind_transport(&self, epoch: i64, session_id: &str, binding: &str) -> RoomResult<()>;
    /// One write: the epoch fence, then the session row's title becomes `title` verbatim and the row
    /// is hidden; a missing row writes nothing; a title another session holds refuses
    /// `TitleConflict`.
    fn label_room_session(&self, epoch: i64, session_id: &str, title: &str) -> RoomResult<()>;
    /// One write: an existing row must carry `title` and source `bot_room`, else
    /// `HostedRoomRefusal`; otherwise the sanitized title held by another session refuses
    /// `HostedRoomRefusal`, else a hidden `bot_room` row is inserted.
    fn ensure_room_member_session(&self, session_id: &str, title: &str) -> RoomResult<String>;
    /// Rename a live room and append its `room.renamed` event in one write.
    fn rename_room(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        event_id: &str,
        name: &str,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Replace the roster and append its before/after event in one fenced write.
    fn replace_members(&self, request: ReplaceMembersRequest<'_>) -> RoomResult<Object>;
    /// Append one immutable event at the room's next sequence in one write.
    fn append_event(&self, request: AppendEventRequest<'_>) -> RoomResult<Object>;
    /// Append the room's settings as one `room.context_set` event by the system actor `room-control`,
    /// resolving what the save omits inside the same write.
    fn save_room_settings(&self, request: SaveRoomSettingsRequest<'_>) -> RoomResult<Object>;
    fn disband_room(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        expected_gateway_id: &str,
        expected_epoch: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Fence a verified authority transfer with a compare-and-swap epoch in one write: an identical
    /// `event_id` replays while the claimed epoch still stands (`AuthoritySupersededError` if
    /// superseded; `EventConflictError` on differing content); a stale authority raises
    /// `AuthorityConflictError`.
    fn claim_authority(&self, request: ClaimAuthorityRequest<'_>) -> RoomResult<Object>;
    /// Take the one router-call claim of `(room_id, discussion_event_id)` for `owner` until
    /// `expires_at`, in one write: inserted when absent, taken over when the stored claim expired at
    /// `now`, else left to its holder.
    fn claim_router_call(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        discussion_event_id: &str,
        owner: &str,
        expires_at: f64,
        now: Option<f64>,
    ) -> RoomResult<bool>;
    /// Delete the claim of `(room_id, discussion_event_id)` in one write, only while `owner` holds it.
    fn release_router_call(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        discussion_event_id: &str,
        owner: &str,
    ) -> RoomResult<()>;
    /// One write on the bound profile's store: `home` joins the member's recorded homes, after those
    /// already recorded, unless it is one of them.
    fn record_member_home(&self, room_id: &str, member_id: &str, home: &str) -> RoomResult<()>;
    /// The member's recorded homes in the bound profile's store, in the order they were first
    /// recorded; `()` when none.
    fn member_homes(&self, room_id: &str, member_id: &str) -> RoomResult<Vec<String>>;
    fn record_attempt_home(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: &str,
        generation: i64,
        home: &str,
    ) -> RoomResult<()>;
    /// The home recorded for the attempt `(task_id, generation)` of this member, whatever its task's
    /// status, or None.
    fn attempt_home(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: &str,
        generation: i64,
    ) -> RoomResult<Option<String>>;
    /// In one read, the homes recorded for this member's attempts whose driver task row on the profile
    /// placement is still that attempt (same execution generation) in `stopping` or `deferred`; each
    /// may still answer for its Stop.
    fn stopping_attempt_homes(&self, room_id: &str, member_id: &str) -> RoomResult<Vec<String>>;
    /// Purge disbanded rooms past the 90-day retention or beyond the newest 512 tombstones, with their
    /// dependent rows, keeping their retired ids.
    fn prune_disbanded_rooms(
        &self,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<i64>;
    /// The stored owner of `room_id` in the bound profile's store, or None.
    fn owner(&self, room_id: &str) -> RoomResult<Option<String>>;
    /// Every room id with a stored owner in the bound profile's store.
    fn owned_rooms(&self) -> RoomResult<BTreeSet<String>>;
    /// Whether the bound profile's store holds an owner for `room_id`, without creating, migrating or
    /// waiting: False when that store, or the part of it that keeps owners, does not exist yet; a
    /// store failure raises `RoomProbeUnavailableError('native room ownership is temporarily
    /// unavailable')`.
    fn probe_room_owner(&self, room_id: &str) -> RoomResult<bool>;
    /// The stored transport binding text for `session_id`, or None.
    fn transport_binding(&self, session_id: &str) -> RoomResult<Option<String>>;
    /// The hosted member check as one read on the bound profile's store: the epoch fence
    /// (`FenceStale`), then owner key, live room, room authority, seated local member,
    /// `guard.home_current`, then, with `guard.task`, the task row's identity, generation, target and
    /// a status `operation` allows.
    fn member_authorized(
        &self,
        guard: &HostedMemberGuard,
        epoch: i64,
        operation: &str,
    ) -> RoomResult<bool>;
    /// One page of rooms, live only unless `include_disbanded`, ordered by `updated_at` descending
    /// then `room_id`; each with `latest_seq`.
    fn list_rooms(
        &self,
        placement: HostedPlacement,
        include_disbanded: bool,
        limit: i64,
        offset: i64,
    ) -> RoomResult<Vec<Object>>;
    /// One room with `latest_seq` and, when one exists, `authority_claim`: the newest
    /// `authority.claimed` event at the room's epoch.
    fn room_state(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        include_disbanded: bool,
    ) -> RoomResult<Object>;
    /// A monotonic log page after `since_seq` within the 2 MiB page budget: `{events, cursor,
    /// latest_seq, has_more, authority}`.
    fn read_events(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        since_seq: i64,
        limit: i64,
        include_disbanded: bool,
    ) -> RoomResult<Object>;
    /// Whether a live room exists, without creating, migrating or waiting: False when the placement's
    /// store, or the part of it that keeps rooms, does not exist yet; a store failure raises
    /// `RoomProbeUnavailableError('hosted room ownership is temporarily unavailable')`.
    fn probe_hosted_room(&self, placement: HostedPlacement, room_id: &str) -> RoomResult<bool>;
    /// Every room the placement's store drives, disbanded ones included, with its per-room flags at
    /// `since`, and the retired room ids; a room whose authority ends in `:gateway-store` was handed
    /// to the gateway and is left out.
    fn group_chat_rooms(
        &self,
        placement: HostedPlacement,
        since: f64,
    ) -> RoomResult<GroupChatRooms>;
    /// The payload of the room's newest event of `kind`, of the newest below `before_seq` when given,
    /// or None.
    fn latest_event_payload(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        kind: &str,
        before_seq: Option<i64>,
    ) -> RoomResult<Option<Object>>;
    /// The event stored under `event_id` in the room, live or disbanded, or None.
    fn event_by_id(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        event_id: &str,
    ) -> RoomResult<Option<Object>>;
    /// The live rooms of the install-wide store whose authority is `handoff_gateway_id` and whose id
    /// the hand-off record does not hold.
    fn fenced_room_ids(&self, handoff_gateway_id: &str) -> RoomResult<BTreeSet<String>>;
    /// One write on the install-wide store: each id joins the hand-off record at `now`; an id already
    /// recorded keeps its first time.
    fn record_room_handoff(&self, room_ids: &[String], now: Option<f64>) -> RoomResult<()>;
    /// Every room of the install-wide store, live or disbanded, whose authority is
    /// `handoff_gateway_id`, recorded or not.
    fn handed_room_ids(&self, handoff_gateway_id: &str) -> RoomResult<BTreeSet<String>>;
    /// Copy the `room_ids` the bound profile's store has never known from the install-wide store and
    /// claim them, in one write on the profile's store; returns the rooms copied.
    fn import_fenced_rooms(
        &self,
        epoch: Option<i64>,
        room_ids: &[String],
        owner: &str,
        local_gateway_id: &str,
        handoff_gateway_id: &str,
        now: Option<f64>,
    ) -> RoomResult<i64>;
}
pub struct OweRoomGrantRevokeRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub member_id: &'a str,
    pub target_url: &'a str,
    pub grant: &'a str,
    pub expires_at: f64,
    pub now: Option<f64>,
}
pub struct HoldRoomGrantRevokeRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub member_id: &'a str,
    pub target_url: &'a str,
    pub grant: &'a str,
    pub expires_at: f64,
    pub now: Option<f64>,
}
pub trait HostedRoomPeerRepository {
    /// Insert or replace the `(room_id, member_id)` link in one write; a new key when `max_links`
    /// links are stored refuses `HostedRoomError('too many stored room links')`.
    fn upsert_room_link_record(
        &self,
        placement: HostedPlacement,
        record: &RoomLinkRecord,
        max_links: i64,
        hold_replaced: bool,
        repin_member: bool,
    ) -> RoomResult<()>;
    /// Drop one room's links in one write and release its held owed revokes; returns the links
    /// dropped.
    fn retire_room_link_records(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        owe_routes: bool,
        revoked_digests: Option<&[String]>,
        now: Option<f64>,
    ) -> RoomResult<i64>;
    /// Record in one write a revoke owed for a grant, keyed `(room_id, member_id,
    /// grant_digest(grant))`, due at `now`, expiring at `expires_at` capped at `now +
    /// MAX_OWED_REVOKE_SECONDS`.
    fn owe_room_grant_revoke(&self, request: OweRoomGrantRevokeRequest<'_>) -> RoomResult<()>;
    /// Hold a grant until Disband commits, in one write: the room row (`RoomNotFoundError`,
    /// `RoomHistoryExpiredError`), then `owe_room_grant_revoke`'s row, held while the room is live and
    /// owed at once after its tombstone.
    fn hold_room_grant_revoke(&self, request: HoldRoomGrantRevokeRequest<'_>) -> RoomResult<()>;
    /// Forget one owed revoke (`retry_at` None), else count an attempt and make it due at `retry_at`;
    /// one write.
    fn settle_room_grant_revoke(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        member_id: &str,
        grant_digest: &str,
        retry_at: Option<f64>,
    ) -> RoomResult<()>;
    /// Delete one attempt's receipt only while it still names `run_id`, in one write; when a row went,
    /// the work-record capture runs in the same transaction.
    fn drop_remote_run_receipt(
        &self,
        placement: HostedPlacement,
        identity: &RemoteRunIdentity,
        run_id: &str,
    ) -> RoomResult<bool>;
    /// Set a link's status and `updated_at`; True when the link exists.
    fn update_room_link_status(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        member_id: &str,
        status: &str,
        now: Option<f64>,
    ) -> RoomResult<bool>;
    /// Delete every link of the room; returns the deleted count.
    fn delete_room_link_records(
        &self,
        placement: HostedPlacement,
        room_id: &str,
    ) -> RoomResult<i64>;
    /// Revoke every grant issued at or before `now` for one exact room scope.
    fn revoke_room_grant_scope(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        expires_at: f64,
        now: Option<f64>,
    ) -> RoomResult<()>;
    /// Reserve a peer room for the claim's authority.
    fn reserve_peer_room(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        expires_at: f64,
        now: Option<f64>,
    ) -> RoomResult<()>;
    fn upsert_remote_run_receipt(
        &self,
        placement: HostedPlacement,
        receipt: &RemoteRunReceipt,
        now: Option<f64>,
    ) -> RoomResult<()>;
    /// Every link as a dict, ordered by `room_id, member_id`.
    fn list_room_link_records(&self, placement: HostedPlacement) -> RoomResult<Vec<Object>>;
    /// Whether the scope has an unexpired revocation at or after `claims.issued_at`.
    fn room_grant_is_revoked(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        now: Option<f64>,
    ) -> RoomResult<bool>;
    /// Whether a live, unrevoked reservation matches the claim's room, member, profile and authority.
    fn peer_room_grant_is_current(
        &self,
        placement: HostedPlacement,
        claims: &RoomGrantClaims,
        now: Option<f64>,
    ) -> RoomResult<bool>;
    /// Whether a live unrevoked reservation of the room and profile exists, without creating,
    /// migrating or waiting; a store failure raises `RoomProbeUnavailableError('peer room ownership is
    /// temporarily unavailable')`.
    fn probe_peer_room_reservation(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        target_profile: &str,
        now: Option<f64>,
    ) -> RoomResult<bool>;
    /// The receipt for one task attempt as a dict, or None.
    fn remote_run_receipt(
        &self,
        placement: HostedPlacement,
        identity: &RemoteRunIdentity,
    ) -> RoomResult<Option<Object>>;
    /// Whether the room still has a link or an owed revoke, held or not, expiring after `now`: a
    /// metadata-only Disband then needs a runtime to settle peer access.
    fn room_has_peer_obligations(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        now: Option<f64>,
    ) -> RoomResult<bool>;
    /// Whether any owed revoke, held or not, is recorded.
    fn owes_room_grant_revokes(&self, placement: HostedPlacement) -> RoomResult<bool>;
    /// Up to `limit` unheld owed revokes due at `now` and unexpired, by `next_attempt_at` then
    /// `created_at`, each as `{room_id, member_id, grant_digest, target_url, grant, attempts}`, read
    /// in one read context.
    fn due_room_grant_revokes(
        &self,
        placement: HostedPlacement,
        limit: i64,
        now: Option<f64>,
    ) -> RoomResult<Vec<Object>>;
    /// In one write: delete the room's held rows expired at `now`, then return the rest as
    /// `{target_url, grant}`: the retained grants Disband must revoke before it can forget them.
    fn held_room_grant_revokes(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        now: Option<f64>,
    ) -> RoomResult<Vec<Object>>;
}
pub trait HostedRoomReplicaRepository {
    /// Store one page idempotently in one write: the replica cap (`ReplicaError('replica room capacity
    /// exhausted')`), epoch regression (`ReplicaEpochRegressionError`), a gap (`ReplicaGapError('page
    /// skips sequences the replica has not stored')`), the 256 MiB event budget, then the events and
    /// the replica row.
    fn ingest_page(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        room_name: &str,
        members_json: &str,
        page: &ReplicaPage,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Continue a replicated room on this gateway at `epoch + 1` in one write: the replica
    /// (`ReplicaError('replica not found')`), not already ours, no live or retired room of that id
    /// (`RoomConflictError`), then the room row, the copied log and the `authority.claimed` event; the
    /// replica is dropped.
    fn promote_replica(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        local_gateway_id: &str,
        reason: &str,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Fence this gateway's stale room authority against a newer observed epoch in one write: the same
    /// lineage replays with `idempotent=True`; an older epoch refuses `ReplicaEpochRegressionError`; a
    /// room this gateway does not hold refuses `ReplicaError`; else the `authority.lost` event and the
    /// room's new authority.
    fn demote_room(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        observed_gateway_id: &str,
        observed_epoch: i64,
        local_gateway_id: &str,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// The stored replica's coverage and authority, else `ReplicaError('replica not found')`.
    fn replica_state(&self, placement: HostedPlacement, room_id: &str) -> RoomResult<Object>;
}
pub struct AcquireLeaseRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub gateway_id: &'a str,
    pub authority_epoch: i64,
    pub process_generation: &'a str,
    pub ttl_seconds: f64,
    pub now: Option<f64>,
}
pub struct SettleTaskRequest<'a> {
    pub attempt: &'a TaskAttempt,
    pub placement: HostedPlacement,
    pub settlement_id: &'a str,
    pub status: TerminalStatus,
    pub result: &'a JsonValue,
    pub now: Option<f64>,
    pub allow_expired_lease: bool,
}
pub struct SettleStoppingTaskRequest<'a> {
    pub identity: &'a HostedTaskIdentity,
    pub lease: &'a DriverLease,
    pub placement: HostedPlacement,
    pub expected_execution_generation: i64,
    pub expected_cancel_generation: i64,
    pub settlement_id: &'a str,
    pub status: TerminalStatus,
    pub result: &'a JsonValue,
    pub now: Option<f64>,
}
pub struct ResolveIndeterminateTaskRequest<'a> {
    pub identity: &'a HostedTaskIdentity,
    pub lease: &'a DriverLease,
    pub placement: HostedPlacement,
    pub expected_execution_generation: i64,
    pub expected_cancel_generation: i64,
    pub settlement_id: &'a str,
    pub status: TerminalStatus,
    pub result: &'a JsonValue,
    pub now: Option<f64>,
}
pub struct ResolveIndeterminateCancellationRequest<'a> {
    pub identity: &'a HostedTaskIdentity,
    pub lease: &'a DriverLease,
    pub placement: HostedPlacement,
    pub expected_execution_generation: i64,
    pub expected_cancel_generation: i64,
    pub cancel_id: &'a str,
    pub now: Option<f64>,
}
pub struct DeferIndeterminateTaskRequest<'a> {
    pub identity: &'a HostedTaskIdentity,
    pub lease: &'a DriverLease,
    pub placement: HostedPlacement,
    pub expected_execution_generation: i64,
    pub expected_cancel_generation: i64,
    pub reason: &'a str,
    pub now: Option<f64>,
}
pub struct DeferUnconfirmedStopRequest<'a> {
    pub identity: &'a HostedTaskIdentity,
    pub lease: &'a DriverLease,
    pub placement: HostedPlacement,
    pub expected_execution_generation: i64,
    pub expected_cancel_generation: i64,
    pub reason: &'a str,
    pub now: Option<f64>,
}
pub trait HostedRoomDriverRepository {
    /// Acquire, extend or take over the room's driver lease; `RoomUnavailableError`,
    /// `StaleLeaseError`, `LeaseHeldError`.
    fn acquire_lease(&self, request: AcquireLeaseRequest<'_>) -> RoomResult<DriverLease>;
    /// Extend an active lease; `StaleLeaseError('driver lease changed during renewal')`.
    fn renew_lease(
        &self,
        lease: &DriverLease,
        placement: HostedPlacement,
        ttl_seconds: f64,
        now: Option<f64>,
    ) -> RoomResult<DriverLease>;
    /// Release an idle lease; an already released lease replays with `idempotent=True`.
    fn release_lease(
        &self,
        lease: &DriverLease,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<LeaseRelease>;
    /// Admit a queued task for a live room; an identical task replays, a different one refuses
    /// `TaskConflictError`.
    fn admit_task(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        payload: &Object,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Start the room's next queued task under an active lease.
    fn start_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<TaskAttempt>;
    /// Settle a running attempt; the settlement replays before the lease check.
    fn settle_task(&self, request: SettleTaskRequest<'_>) -> RoomResult<Object>;
    /// Settle a stopping task that completed before its stop.
    fn settle_stopping_task(&self, request: SettleStoppingTaskRequest<'_>) -> RoomResult<Object>;
    /// Settle an indeterminate task from reconciled evidence.
    fn resolve_indeterminate_task(
        &self,
        request: ResolveIndeterminateTaskRequest<'_>,
    ) -> RoomResult<Object>;
    /// Cancel an indeterminate task with a cancellation proof.
    fn resolve_indeterminate_cancellation(
        &self,
        request: ResolveIndeterminateCancellationRequest<'_>,
    ) -> RoomResult<Object>;
    /// Return an indeterminate task to the queue.
    fn requeue_indeterminate_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_execution_generation: i64,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Defer an indeterminate task as retryable.
    fn defer_indeterminate_task(
        &self,
        request: DeferIndeterminateTaskRequest<'_>,
    ) -> RoomResult<Object>;
    /// Defer a stopping task its member never confirmed stopped, as retryable, never cancelled: lease
    /// first, then the task must be `stopping` at both generations (`StaleTaskError('stopping task
    /// generation changed')`); the same deferral replays with `idempotent=True`.
    fn defer_unconfirmed_stop(
        &self,
        request: DeferUnconfirmedStopRequest<'_>,
    ) -> RoomResult<Object>;
    /// Return a deferred task to the queue.
    fn requeue_deferred_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_execution_generation: i64,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    fn reopen_deferred_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        placement: HostedPlacement,
        expected_execution_generation: i64,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    fn mark_attempt_indeterminate(
        &self,
        attempt: &TaskAttempt,
        lease: &DriverLease,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<()>;
    /// Return a running attempt the member never admitted to the queue.
    fn requeue_not_admitted_task(
        &self,
        attempt: &TaskAttempt,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Cancel a queued or deferred task directly.
    fn cancel_task(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        cancel_id: &str,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Request the two-phase stop of running work.
    fn begin_task_cancel(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        cancel_id: &str,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Complete an acknowledged stop.
    fn complete_task_cancel(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
        cancel_id: &str,
        expected_cancel_generation: i64,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// Mark running tasks of other leases indeterminate and read the queued and indeterminate
    /// identities.
    fn recover_room(
        &self,
        lease: &DriverLease,
        placement: HostedPlacement,
        now: Option<f64>,
    ) -> RoomResult<RoomRecovery>;
    /// Delete published terminal tasks past the retention and count bounds; returns the deleted count.
    fn prune_published_terminal_tasks(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        now: Option<f64>,
        retention_seconds: f64,
        retain: i64,
    ) -> RoomResult<i64>;
    /// One task view; `TaskConflictError` for a missing task, another turn or a stored payload that
    /// fails its check.
    fn get_task(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
    ) -> RoomResult<Object>;
    /// The room's tasks in `(source_event_seq, created_at, task_id)` order, optionally of one status.
    fn list_tasks(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        status: Option<TaskStatus>,
    ) -> RoomResult<Vec<Object>>;
    /// The room's task with this id, whichever turn it is bound to, or None.
    fn task_by_id(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        task_id: &str,
    ) -> RoomResult<Option<Object>>;
    /// Deferred and terminal tasks in admission order without a matching publication in this room.
    fn unpublished_tasks(
        &self,
        placement: HostedPlacement,
        room_id: &str,
    ) -> RoomResult<Vec<Object>>;
    /// `({status: count}, the tasks in `statuses` in `list_tasks` order)` for one room from one read:
    /// every status is counted, only the asked ones are read as task views.
    fn room_task_summary(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        statuses: &[String],
    ) -> RoomResult<TaskSummary>;
    /// Each live room of the placement by `room_id`, with its `RoomChangeRows` over the tasks in
    /// `statuses`; disbanded rooms are left out, and a placement holding no rooms answers no rows.
    fn room_change_rows(
        &self,
        placement: HostedPlacement,
        statuses: &[String],
        room_id: Option<&str>,
    ) -> RoomResult<BTreeMap<String, RoomChangeRows>>;
    /// The task bound to the identity's thread and turn, whatever its task id, or None.
    fn get_task_for_turn(
        &self,
        identity: &HostedTaskIdentity,
        placement: HostedPlacement,
    ) -> RoomResult<Option<Object>>;
}
pub trait HostedRoomPolicyRepository {
    /// Sync the room's policy cursor through `latest_seq`, then read the bounded snapshot;
    /// `RoomNotFoundError` and `PolicyProjectionError`.
    fn snapshot(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        latest_seq: i64,
        max_active_events: i64,
    ) -> RoomResult<PolicySnapshot>;
    /// Drop the active policy events and rows of the room's completed threads in one write.
    fn compact_completed(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        max_active_events: i64,
    ) -> RoomResult<()>;
    /// Whether the task's terminal (or, for `deferred`, this generation's deferral) publication is
    /// recorded.
    fn publication_exists(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        task_id: &str,
        status: &str,
        execution_generation: i64,
        max_active_events: i64,
    ) -> RoomResult<bool>;
    /// The room events a task's policy projection reads, in sequence order; `ValueError` for a bad
    /// input context, `PolicyProjectionError`.
    fn events_for_task(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        source_event_seq: i64,
        input_context: Option<&Object>,
        task_id: Option<&str>,
        max_active_events: i64,
    ) -> RoomResult<Vec<Object>>;
}
pub struct PutRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub upload_id: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub mime: &'a str,
    pub data: &'a [u8],
    pub now: Option<f64>,
}
pub struct CommitMessageWithReceiptRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub event_id: &'a str,
    pub manifest: &'a [Object],
    pub recipient_member_ids: &'a [String],
    pub viewer_access: bool,
    pub retention_seconds: Option<f64>,
    pub hold_until_event: bool,
    pub now: Option<f64>,
}
pub struct ReadRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub attachment_id: &'a str,
    pub recipient_member_id: Option<&'a str>,
    pub event_id: Option<&'a str>,
    pub viewer: bool,
    pub now: Option<f64>,
}
pub struct ReadRangeRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub attachment_id: &'a str,
    pub recipient_member_id: &'a str,
    pub event_id: &'a str,
    pub offset: i64,
    pub length: i64,
    pub now: Option<f64>,
}
pub struct ReadViewerRequest<'a> {
    pub placement: HostedPlacement,
    pub room_id: &'a str,
    pub attachment_id: &'a str,
    pub event_id: Option<&'a str>,
    pub recipient_member_id: Option<&'a str>,
    pub authority_gateway_id: &'a str,
    pub authority_epoch: i64,
    pub now: Option<f64>,
}
pub trait HostedRoomAttachmentRepository {
    /// Run the store's attachment setup unless this process already ran it on that store: the
    /// attachment records, the reconciliation of the commitments their durable events name, and the
    /// prune of expired rows and their blobs.
    fn prepare(&self, placement: HostedPlacement, now: Option<f64>) -> RoomResult<()>;
    /// Prune expired uploads, then store one upload idempotently with its blob;
    /// `AttachmentConflictError`, `AttachmentQuotaError`, `AttachmentIntegrityError`.
    fn put(&self, request: PutRequest<'_>) -> RoomResult<Object>;
    /// Commit a message's uploads to its event and frozen recipient set in one write.
    fn commit_message_with_receipt(
        &self,
        request: CommitMessageWithReceiptRequest<'_>,
    ) -> RoomResult<AttachmentCommit>;
    /// Return an unpublished commitment's rows to `uploaded`; returns the changed count.
    fn abort_message_commit(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        event_id: &str,
        attachment_ids: &[String],
        now: Option<f64>,
    ) -> RoomResult<i64>;
    /// A committed attachment's verified bytes for a recipient or viewer; `AttachmentNotFoundError`,
    /// `AttachmentIntegrityError`.
    fn read(&self, request: ReadRequest<'_>) -> RoomResult<AttachmentData>;
    /// A committed attachment's metadata for a recipient, without reading its bytes.
    fn describe(
        &self,
        placement: HostedPlacement,
        room_id: &str,
        attachment_id: &str,
        recipient_member_id: &str,
        event_id: &str,
        now: Option<f64>,
    ) -> RoomResult<Object>;
    /// One byte range of a committed attachment for a recipient; `AttachmentError('attachment range
    /// starts past the end')`.
    fn read_range(&self, request: ReadRangeRequest<'_>) -> RoomResult<AttachmentData>;
    /// A viewer read fenced on the room's authority before and after the byte read;
    /// `AttachmentNotFoundError`.
    fn read_viewer(&self, request: ReadViewerRequest<'_>) -> RoomResult<AttachmentData>;
}

pub const TASK_STATUSES: &[&str] = &[
    "queued",
    "running",
    "settled",
    "failed",
    "cancelled",
    "indeterminate",
    "deferred",
    "stopping",
];
pub const TERMINAL_STATUSES: &[&str] = &["settled", "failed", "cancelled"];
pub const SHOWN_TASK_STATUSES: &[&str] =
    &["queued", "running", "stopping", "indeterminate", "deferred"];
pub const MAX_OWED_REVOKE_SECONDS: u64 = 30 * 24 * 60 * 60;
pub const MAX_OWED_REVOKES_PER_MEMBER: usize = 4;
pub const MAX_OWED_REVOKES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostedRoomError {
    Room {
        kind: RoomErrorKind,
        message: String,
    },
    Store(PersistenceError),
}
impl HostedRoomError {
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Room { kind, .. } => kind.reason(),
            Self::Store(e) => e.refusal_reason(),
        }
    }
}
impl From<PersistenceError> for HostedRoomError {
    fn from(value: PersistenceError) -> Self {
        Self::Store(value)
    }
}
impl fmt::Display for HostedRoomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Room { message, .. } => f.write_str(message),
            Self::Store(e) => fmt::Display::fmt(e, f),
        }
    }
}
impl std::error::Error for HostedRoomError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store(e) => Some(e),
            _ => None,
        }
    }
}

impl fmt::Debug for RoomLinkRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoomLinkRecord")
            .field("room_id", &self.room_id)
            .field("member_id", &self.member_id)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}
fn task_identifier(value: &str, label: &str) -> RoomResult<String> {
    let value = value.trim();
    if value.len() > 128
        || !value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c))
    {
        return Err(HostedRoomError::Room {
            kind: RoomErrorKind::DriverValidationError,
            message: format!("invalid {label}"),
        });
    }
    Ok(value.to_owned())
}
impl HostedTaskIdentity {
    pub fn new(room_id: &str, task_id: &str, thread_id: &str, turn_id: &str) -> RoomResult<Self> {
        Ok(Self {
            room_id: task_identifier(room_id, "room_id")?,
            task_id: task_identifier(task_id, "task_id")?,
            thread_id: task_identifier(thread_id, "thread_id")?,
            turn_id: task_identifier(turn_id, "turn_id")?,
        })
    }
    pub fn room_id(&self) -> &str {
        &self.room_id
    }
    pub fn task_id(&self) -> &str {
        &self.task_id
    }
    pub fn thread_id(&self) -> &str {
        &self.thread_id
    }
    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }
}

/// Use only the digest in diagnostic records.
pub fn grant_digest(grant: &str) -> String {
    format!("{:x}", Sha256::digest(grant.as_bytes()))
}

/// Read the two URL-safe base64 segments. The grant payload is untrusted and
/// only informs revocation scheduling, never authorization.
fn decode_segment(segment: &str) -> Option<Vec<u8>> {
    let mut bits = 0;
    let mut acc = 0u16;
    let mut out = Vec::new();
    for c in segment.trim_end_matches('=').bytes() {
        let sextet = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u16::from(sextet);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    (bits != 6).then_some(out)
}
fn expiry(grant: &str) -> Option<f64> {
    let (encoded, signature) = grant.split_once('.')?;
    let payload = decode_segment(encoded)?;
    decode_segment(signature)?;
    if !payload.is_ascii() {
        return None;
    }
    let claims: JsonValue = serde_json::from_slice(&payload).ok()?;
    let fallback = claims.get("expires_at")?;
    let value = claims.get("status_expires_at").unwrap_or(fallback);
    match value {
        JsonValue::String(s) => s.trim().parse().ok(),
        JsonValue::Bool(b) => Some(u8::from(*b) as f64),
        n => n.as_f64(),
    }
}

pub fn room_grant_hard_expiry(grant: &str, now: Option<f64>) -> f64 {
    expiry(grant).unwrap_or_else(|| {
        now.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64()
        }) + MAX_OWED_REVOKE_SECONDS as f64
    })
}

crate::native::records::record! {
    RoomGrantClaims {
        room_id,
        home_install_id,
        authority_gateway_id,
        authority_epoch,
        member_id,
        target_install_id,
        target_profile,
        issued_at,
    }
}

crate::native::records::record! {
    RemoteRunIdentity {
        room_id,
        home_install_id,
        authority_gateway_id,
        authority_epoch,
        member_id,
        target_install_id,
        target_profile,
        task_id,
        execution_generation,
    }
}

crate::native::records::record! {
    RemoteRunReceipt {
        room_id,
        home_install_id,
        authority_gateway_id,
        authority_epoch,
        member_id,
        target_install_id,
        target_profile,
        task_id,
        execution_generation,
        run_id,
        session_id,
    }
}

crate::native::records::record! {
    ReplicaPage {
        authority_gateway_id,
        authority_epoch,
        events,
        latest_seq,
    }
}

crate::native::records::record! {
    DriverLease {
        room_id,
        gateway_id,
        authority_epoch,
        process_generation,
        lease_generation,
        expires_at,
        reclaimed => false,
    }
}

crate::native::records::record! {
    AttachmentData {
        attachment,
        data,
    }
}

crate::native::records::record! {
    GroupChatRoom {
        room_id,
        disbanded,
        active_since,
        created_since,
        linked,
    }
}

crate::native::failure::named! {
    HostedRoomRefusal: ["PersistenceError", "Exception"],
    OwedRevokesFullError: ["HostedRoomError", "PersistenceError", "ValueError", "Exception"],
    EventAttachmentConflictError: ["EventCursorConflictError", "HostedRoomError", "Conflict", "PersistenceError", "ValueError", "Exception"],
    AuthoritySupersededError: ["AuthorityConflictError", "HostedRoomError", "Conflict", "PersistenceError", "ValueError", "Exception"],
    ReplicaError: ["HostedRoomError", "PersistenceError", "ValueError", "Exception"],
    DriverValidationError: ["DriverStateError", "PersistenceError", "ValueError", "Exception"],
    AttachmentQuotaError: ["AttachmentError", "PersistenceError", "ValueError", "Exception"],
    AttachmentIntegrityError: ["AttachmentError", "PersistenceError", "ValueError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identifiers_are_checked_and_trimmed() {
        let id = HostedTaskIdentity::new("  R1  ", "t:1", "a_b", "b.c-d").unwrap();
        assert_eq!(id.room_id(), "R1");
        for bad in ["-a", "a b", "a/b", "日本", "", &"a".repeat(129)] {
            assert_eq!(
                HostedTaskIdentity::new("r", bad, "x", "y")
                    .unwrap_err()
                    .to_string(),
                "invalid task_id"
            );
        }
        assert!(HostedTaskIdentity::new("r", &"a".repeat(128), "x", "y").is_ok());
    }
    #[test]
    fn unsigned_grant_horizon_and_fallback() {
        assert_eq!(
            grant_digest("room"),
            "1f1c5b2fad778434024f1537986346927917f4755a6e7d3fd91f22653b7c3132"
        );
        assert_eq!(
            room_grant_hard_expiry(
                "eyJleHBpcmVzX2F0IjoxMiwic3RhdHVzX2V4cGlyZXNfYXQiOiIzNCJ9.YQ",
                None
            ),
            34.
        );
        assert_eq!(
            room_grant_hard_expiry("eyJleHBpcmVzX2F0IjoxMn0=.YQ==", None),
            12.
        );
        for invalid in [
            "eyJleHBpcmVzX2F0IjoxMn0.a",
            "bad",
            "e30.YQ",
            "eyJzdGF0dXNfZXhwaXJlc19hdCI6MzR9.YQ",
        ] {
            assert_eq!(room_grant_hard_expiry(invalid, Some(10.)), 2592010.);
        }
    }
    #[test]
    fn refusal_and_terminal_codes_are_stable() {
        assert_eq!(
            RoomErrorKind::AuthoritySupersededError.reason(),
            Some("authority_conflict")
        );
        assert_eq!(
            RoomErrorKind::RoomHeldGrantsPendingError.reason(),
            Some("room_disbanding_retry")
        );
        assert!(TERMINAL_STATUSES.contains(&TaskStatus::Cancelled.as_str()));
        assert!(!SHOWN_TASK_STATUSES.contains(&TaskStatus::Cancelled.as_str()));
        assert!(SHOWN_TASK_STATUSES.contains(&TaskStatus::Stopping.as_str()));
    }
}
