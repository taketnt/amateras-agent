//! Local room-link admission. No outbound request, bearer-token forwarding or credential logging.
use super::{
    hosted_room_peer::{
        saved_machine_url, validate_room_link_url, GatewayRoomCatalog, PROTOCOL_VERSION,
    },
    platforms::api_server_room_grants::{identifier, RoomGrants},
    session_controls::{denied, fields, invalid, text, ControlResult},
};
use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::{json, Value};
pub const TARGET_METHODS: [&str; 2] = ["groups.peer.invite", "groups.peer.revoke"];
fn mismatch() -> AuthorityRefusal {
    AuthorityRefusal::new("peer_target_mismatch")
}
pub fn room_link(grants: Option<&RoomGrants<'_>>, durable: bool, available: bool) -> Value {
    let disabled = |reason: &str| json!({"enabled":false,"reason":reason});
    let Some(g) = grants else {
        return disabled("api_server_required");
    };
    if !durable {
        return disabled("durable_run_storage_required");
    }
    if !available {
        return disabled("gateway_roomlink_secret_unavailable");
    }
    let Ok(catalog) = GatewayRoomCatalog::from_mapping(g.catalog) else {
        return disabled("execution_policy_unsupported");
    };
    if g.catalog["installation_id"] != g.installation
        || g.catalog["execution_policy"]["target_profile"] != g.profile
    {
        return disabled("execution_policy_unsupported");
    }
    json!({"enabled":true,"profile":g.profile,"catalog":g.catalog,"endpoint":catalog.endpoint_mapping()})
}
/// Store room grants privately in the local installation. Only the opaque handle
/// is exposed to application code. No provider keys or remote calls are involved.
pub trait GrantVault {
    fn deposit(&mut self, grant: String) -> ControlResult<String>;
    fn lookup(&self, handle: &str) -> ControlResult<&str>;
}
pub fn dispatch_target(
    g: &RoomGrants<'_>,
    vault: &mut impl GrantVault,
    method: &str,
    p: &Value,
    operator: bool,
    durable: bool,
    now: f64,
) -> ControlResult {
    if !operator {
        return Err(denied());
    }
    match method {
        "groups.peer.invite" => {
            fields(
                p,
                &[
                    "room_id",
                    "home_install_id",
                    "authority_gateway_id",
                    "member_id",
                    "authority_epoch",
                    "ttl_seconds",
                    "status_ttl_seconds",
                ],
            )?;
            if p["authority_epoch"].as_i64().is_none_or(|n| n <= 0) {
                return Err(invalid());
            }
            if room_link(Some(g), durable, true)["enabled"] != true {
                return Err(AuthorityRefusal::new("room_link_unavailable"));
            }
            let invitation = g
                .issue_invitation(true, p, now)
                .map_err(|(_, code)| AuthorityRefusal::new(code))?;
            let handle = vault.deposit(text(&invitation["grant"])?.to_owned())?;
            Ok(
                json!({"grant_handle":handle,"target_profile":g.profile,"catalog":g.catalog,"endpoint":g.catalog["endpoint"]}),
            )
        }
        "groups.peer.revoke" => {
            fields(p, &["grant_handle"])?;
            let grant = vault.lookup(text(&p["grant_handle"])?)?;
            g.revoke(&format!("HermesRoom {grant}"), &json!({}), now)
                .map_err(|(_, code)| AuthorityRefusal::new(code))?;
            Ok(json!({"revoked":true}))
        }
        _ => Err(invalid()),
    }
}
/// An authenticated capability proof, already verified locally for this handle.
pub fn probe_grant(
    probe: &Value,
    catalog: &GatewayRoomCatalog,
    scope: &Value,
) -> ControlResult<()> {
    let live = GatewayRoomCatalog::from_mapping(&probe["catalog"]).map_err(|_| mismatch())?;
    let expected = scope.as_object().ok_or_else(invalid)?;
    if live.as_mapping() != catalog.as_mapping()
        || expected.iter().any(|(k, v)| probe.get(k) != Some(v))
    {
        return Err(mismatch());
    }
    Ok(())
}
pub struct Route {
    pub scope: Value,
    pub target_url: String,
    pub target_profile: String,
    pub target_install_id: String,
    pub capability_digest: String,
    pub execution_policy_digest: String,
    pub grant_handle: String,
}
pub trait PeerService {
    /// Authorize access and return a consistent snapshot including current authority and members.
    fn snapshot(&self, room: &str) -> ControlResult;
    /// Resolve a local, verified and unexpired grant proof. Never initiate a probe here.
    fn proof(&self, handle: &str, url: &str) -> ControlResult;
    /// Under the room lock recheck authority id, epoch and member before persisting.
    fn compare_and_publish(
        &mut self,
        route: &Route,
        catalog: &GatewayRoomCatalog,
    ) -> ControlResult<()>;
    fn record_revoke(&mut self, route: &Route, hold: bool) -> ControlResult<()>;
}
pub fn publish_route(
    host: &mut impl PeerService,
    route: &Route,
    catalog: &GatewayRoomCatalog,
) -> ControlResult<()> {
    if let Err(err) = host.compare_and_publish(route, catalog) {
        host.record_revoke(route, err.reason == "room_disbanding_retry")?;
        return Err(err);
    }
    Ok(())
}
pub fn register(host: &mut impl PeerService, p: &Value) -> ControlResult {
    fields(
        p,
        &[
            "room_id",
            "member_id",
            "target_profile",
            "grant_handle",
            "connection_id",
            "target_url",
            "catalog",
        ],
    )?;
    let room = text(&p["room_id"])?;
    let member = text(&p["member_id"])?;
    let profile = text(&p["target_profile"])?;
    let handle = text(&p["grant_handle"])?;
    let relay = !p["connection_id"].is_null();
    let (url, security) = if relay {
        if !p["target_url"].is_null() {
            return Err(invalid());
        }
        (
            saved_machine_url(text(&p["connection_id"])?, profile).map_err(|_| invalid())?,
            "saved_machine",
        )
    } else {
        validate_room_link_url(text(&p["target_url"])?).map_err(|_| invalid())?
    };
    let catalog = GatewayRoomCatalog::from_mapping(&p["catalog"]).map_err(|_| invalid())?;
    let c = catalog.as_mapping();
    let state = host.snapshot(room)?;
    if state["room_id"] != room
        || !identifier(&state["authority_gateway_id"])
        || state["authority_epoch"].as_i64().is_none_or(|e| e <= 0)
    {
        return Err(mismatch());
    }
    let m = state["members"]
        .as_array()
        .and_then(|a| a.iter().find(|m| m["member_id"] == member))
        .ok_or_else(mismatch)?;
    let target = &m["target"];
    if target["kind"] != "peer"
        || target["installation_id"] != c["installation_id"]
        || target["capability_digest"] != c["catalog_digest"]
        || target["profile"] != profile
        || c["execution_policy"]["target_profile"] != profile
        || (!relay && c["endpoint"]["url"] != url.as_str())
    {
        return Err(mismatch());
    }
    let scope = json!({"room_id":room,"member_id":member,"authority_epoch":state["authority_epoch"],"home_install_id":state["authority_gateway_id"],
        "authority_gateway_id":state["authority_gateway_id"],"target_profile":profile});
    let proof = host
        .proof(handle, &url)
        .map_err(|e| match e.reason.as_str() {
            "invalid_room_grant" | "room_reauthorization_required" => e,
            _ => AuthorityRefusal::new("peer_unreachable"),
        })?;
    probe_grant(&proof, &catalog, &scope)?;
    let route = Route {
        scope,
        target_url: url,
        target_install_id: text(&c["installation_id"])?.into(),
        target_profile: profile.into(),
        capability_digest: text(&c["catalog_digest"])?.into(),
        execution_policy_digest: text(&c["execution_policy"]["policy_digest"])?.into(),
        grant_handle: handle.into(),
    };
    if state["disbanded"] == true || state["disbanding"] == true {
        let hold = state["disbanding"] == true;
        host.record_revoke(&route, hold)?;
        return Err(AuthorityRefusal::new(if hold {
            "room_disbanding_retry"
        } else {
            "not_found"
        }));
    }
    if c["text"] != true
        || c["attachments"] != false
        || !c["protocol_versions"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_u64() == Some(PROTOCOL_VERSION)))
        || (!relay
            && !c["link_modes"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == "direct")))
    {
        return Err(AuthorityRefusal::new("peer_target_unsupported"));
    }
    publish_route(host, &route, &catalog)?;
    Ok(
        json!({"registered":true,"mode":if relay{"relay"}else{"direct"},"transport_security":security,"target_install_id":route.target_install_id,"target_profile":profile}),
    )
}

crate::native::inputs::fields! {
    Params {
        catalog,
        connection_id,
        grant,
        target_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        capability_digest,
        installation_id,
        kind,
        profile,
    }
}

crate::native::inputs::required! {
    Catalog {
        endpoint,
    }
    Claims {
        expires_at,
        target_install_id,
        target_profile,
    }
    Invitation {
        grant,
        target_profile,
    }
    Link {
        profile,
    }
    Params {
        grant,
    }
    Room {
        members,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Member {
        target || {},
    }
    Probe {
        catalog,
    }
}

crate::native::inputs::checks! {
    Params {
        target_url_is_not_null ["target_url"] ne => null,
    }
    Target {
        kind_is_not_peer ["kind"] ne => "peer",
    }
}
