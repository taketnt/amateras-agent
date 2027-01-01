//! Room grants use the current target profile and the installation-wide
//! peer reservation store. Signing keys never enter the HTTP adapter.
use crate::persistence::gateway::hosted_rooms::{
    HostedPlacement::Shared, HostedRoomPeerRepository, RoomGrantClaims,
};
use serde_json::{json, Value};
pub type Failure = (u16, &'static str);
pub type Reply = Result<Value, Failure>;
const INVALID: Failure = (401, "invalid_room_grant");
const RENEW: Failure = (403, "room_reauthorization_required");
const UNAVAILABLE: Failure = (503, "room_grant_store_unavailable");
const INVITATION: Failure = (400, "invalid_room_invitation");
const REFRESH: Failure = (400, "invalid_room_grant_refresh");
pub const IDENTITY: [&str; 5] = [
    "room_id",
    "home_install_id",
    "authority_gateway_id",
    "authority_epoch",
    "member_id",
];
pub const ROUTES: &[(&str, &str)] = &[
    ("POST", "/v1/room-members/invitations"),
    ("GET", "/v1/room-members/capabilities"),
    ("POST", "/v1/room-members/grants/refresh"),
    ("POST", "/v1/room-members/grants/revoke"),
    ("POST", "/v1/room-members/runs/close"),
];
pub fn room_grant_token(authorization: &str) -> Option<&str> {
    let (scheme, token) = authorization.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("HermesRoom")
        && !token.is_empty()
        && token.len() <= 16384
        && token.bytes().all(|b| b.is_ascii_graphic()))
    .then_some(token)
}
pub fn identifier(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() <= 256
            && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:@/-".contains(&b))
    })
}
pub fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn identity(v: &Value) -> Option<Value> {
    let mut out = json!({});
    for key in IDENTITY {
        if key == "authority_epoch" {
            if v[key].as_i64()? <= 0 {
                return None;
            }
        } else if !identifier(&v[key]) {
            return None;
        }
        out[key] = v[key].clone()
    }
    Some(out)
}
fn hard_expiry(v: &Value) -> Option<f64> {
    v.get("status_expires_at")
        .unwrap_or(&v["expires_at"])
        .as_f64()
}
fn store_claims(v: &Value) -> Result<RoomGrantClaims, Failure> {
    let get = |key: &str| v[key].as_str().map(str::to_owned).ok_or(INVALID);
    Ok(RoomGrantClaims {
        room_id: get("room_id")?,
        home_install_id: get("home_install_id")?,
        authority_gateway_id: get("authority_gateway_id")?,
        authority_epoch: v["authority_epoch"].as_i64().ok_or(INVALID)?,
        member_id: get("member_id")?,
        target_install_id: get("target_install_id")?,
        target_profile: get("target_profile")?,
        issued_at: v["issued_at"].as_f64().ok_or(INVALID)?,
    })
}
/// Supplied by the trusted local authority. Return claims only after signature
/// verification. Implementations must reject malformed and duplicate fields.
pub trait GrantCodec {
    fn verify_signature(&self, token: &str) -> Option<Value>;
    fn sign(&self, claims: &Value) -> Option<String>;
    fn fresh_id(&self) -> Option<String>;
}
pub struct RoomGrants<'a> {
    pub profile: &'a str,
    pub installation: &'a str,
    pub catalog: &'a Value,
    pub codec: &'a dyn GrantCodec,
    pub store: &'a dyn HostedRoomPeerRepository,
}
impl RoomGrants<'_> {
    fn policy(&self) -> Result<&Value, Failure> {
        let policy = &self.catalog["execution_policy"];
        if !digest(&policy["policy_digest"])
            || !digest(&self.catalog["catalog_digest"])
            || policy["target_profile"] != self.profile
            || !matches!(policy["approval_mode"].as_str(), Some("manual" | "smart"))
            || self.catalog["installation_id"] != self.installation
        {
            return Err(RENEW);
        }
        Ok(policy)
    }
    pub fn require_unchanged_policy(&self, claims: &Value) -> Result<&Value, Failure> {
        let p = self.policy()?;
        if p["policy_digest"] != claims["execution_policy_digest"] {
            return Err(RENEW);
        }
        Ok(p)
    }
    fn decode(&self, authorization: &str, permission: &str, now: f64) -> Reply {
        let token = room_grant_token(authorization).ok_or(INVALID)?;
        let v = self.codec.verify_signature(token).ok_or(INVALID)?;
        let issued = v["issued_at"].as_f64().ok_or(INVALID)?;
        let end = v["expires_at"].as_f64().ok_or(INVALID)?;
        let hard = hard_expiry(&v).ok_or(INVALID)?;
        let permissions = v["permissions"].as_array().ok_or(INVALID)?;
        if v["version"] != 2
            || identity(&v).is_none()
            || !identifier(&v["grant_id"])
            || !identifier(&v["target_profile"])
            || !identifier(&v["target_install_id"])
            || !digest(&v["execution_policy_digest"])
            || v["target_profile"] != self.profile
            || v["target_install_id"] != self.installation
            || !now.is_finite()
            || issued > end
            || issued == end
            || end > hard
            || end - issued > 86400.0
            || hard - issued > 2592000.0
            || now < issued - 30.0
            || now >= (if permission == "dispatch" { end } else { hard })
            || !permissions
                .iter()
                .all(|p| matches!(p.as_str(), Some("approve" | "dispatch" | "status" | "stop")))
            || !permissions.iter().any(|p| p == permission)
        {
            return Err(INVALID);
        }
        Ok(v)
    }
    pub fn room_run_claims(&self, authorization: &str, permission: &str, now: f64) -> Reply {
        let v = self.decode(authorization, permission, now)?;
        let c = store_claims(&v)?;
        if self
            .store
            .room_grant_is_revoked(Shared, &c, Some(now))
            .map_err(|_| UNAVAILABLE)?
            || !self
                .store
                .peer_room_grant_is_current(Shared, &c, Some(now))
                .map_err(|_| UNAVAILABLE)?
        {
            return Err(RENEW);
        }
        Ok(v)
    }
    fn signed(&self, claims: &Value) -> Result<String, Failure> {
        let token = self
            .codec
            .sign(claims)
            .filter(|s| {
                !s.is_empty() && s.len() <= 16384 && s.bytes().all(|b| b.is_ascii_graphic())
            })
            .ok_or(UNAVAILABLE)?;
        if self.codec.verify_signature(&token).as_ref() != Some(claims) {
            return Err(UNAVAILABLE);
        }
        Ok(token)
    }
    pub fn issue_invitation(&self, operator_authorized: bool, body: &Value, now: f64) -> Reply {
        if !operator_authorized {
            return Err((401, "invalid_api_key"));
        }
        let mut claims = identity(body).ok_or(INVITATION)?;
        if !now.is_finite()
            || body.as_object().ok_or(INVITATION)?.keys().any(|k| {
                !IDENTITY.contains(&k.as_str())
                    && !matches!(
                        k.as_str(),
                        "grant_id" | "ttl_seconds" | "status_ttl_seconds"
                    )
            })
        {
            return Err(INVITATION);
        }
        let ttl = body
            .get("ttl_seconds")
            .map_or(Some(3600.), Value::as_f64)
            .ok_or(INVITATION)?;
        let horizon = body
            .get("status_ttl_seconds")
            .map_or(Some(ttl), Value::as_f64)
            .ok_or(INVITATION)?;
        if !(60.0..=86400.0).contains(&ttl) || !(ttl..=2592000.).contains(&horizon) {
            return Err(INVITATION);
        }
        claims["grant_id"] = match body.get("grant_id") {
            Some(v) => v.clone(),
            None => json!(format!(
                "grant-{}",
                self.codec.fresh_id().ok_or(UNAVAILABLE)?
            )),
        };
        claims["target_profile"] = json!(self.profile);
        claims["target_install_id"] = json!(self.installation);
        if !["grant_id", "target_profile", "target_install_id"]
            .iter()
            .all(|&k| identifier(&claims[k]))
        {
            return Err(INVITATION);
        }
        claims["version"] = json!(2);
        claims["execution_policy_digest"] = self.policy()?["policy_digest"].clone();
        claims["permissions"] = json!(["approve", "dispatch", "status", "stop"]);
        claims["issued_at"] = json!(now);
        claims["expires_at"] = json!(now + ttl);
        claims["status_expires_at"] = json!(now + horizon);
        let token = self.signed(&claims)?;
        self.store
            .reserve_peer_room(Shared, &store_claims(&claims)?, now + horizon, Some(now))
            .map_err(|_| UNAVAILABLE)?;
        Ok(
            json!({"object":"hermes.room_member.invitation","grant":token,"target_profile":self.profile,
            "catalog":self.catalog,"expires_at":now+ttl,"status_expires_at":now+horizon}),
        )
    }
    pub fn capabilities(&self, authorization: &str, now: f64) -> Reply {
        let claims = self.room_run_claims(authorization, "status", now)?;
        self.policy()?;
        let mut result = identity(&claims).ok_or(INVALID)?;
        result["object"] = json!("hermes.room_member.capabilities");
        result["target_profile"] = json!(self.profile);
        result["catalog"] = self.catalog.clone();
        Ok(result)
    }
    pub fn refresh(&self, authorization: &str, body: &Value, now: f64) -> Reply {
        if body
            .as_object()
            .ok_or(REFRESH)?
            .keys()
            .any(|k| k != "ttl_seconds")
        {
            return Err(REFRESH);
        }
        let mut claims = self.room_run_claims(authorization, "dispatch", now)?;
        let policy = self.require_unchanged_policy(&claims)?;
        let hard = hard_expiry(&claims).ok_or(INVALID)?;
        let ttl = body
            .get("ttl_seconds")
            .map_or(Some(86400.), Value::as_f64)
            .filter(|t| *t > 0.)
            .ok_or(REFRESH)?;
        let end = (now + ttl.min(86400.)).min(hard);
        if end <= now {
            return Err(INVALID);
        }
        claims["grant_id"] = json!(format!(
            "grant-refresh-{}",
            self.codec.fresh_id().ok_or(UNAVAILABLE)?
        ));
        if !identifier(&claims["grant_id"]) {
            return Err(UNAVAILABLE);
        }
        claims["issued_at"] = json!(now);
        claims["expires_at"] = json!(end);
        claims["status_expires_at"] = json!(hard);
        let token = self.signed(&claims)?;
        Ok(
            json!({"object":"hermes.room_member.grant","grant":token,"expires_at":end,"status_expires_at":hard,"execution_policy":policy}),
        )
    }
    pub fn revoke(&self, authorization: &str, body: &Value, now: f64) -> Reply {
        if body != &json!({}) {
            return Err((400, "invalid_room_grant_revoke"));
        }
        let claims = self.decode(authorization, "status", now)?;
        self.store
            .revoke_room_grant_scope(
                Shared,
                &store_claims(&claims)?,
                hard_expiry(&claims).ok_or(INVALID)?,
                Some(now),
            )
            .map_err(|_| UNAVAILABLE)?;
        Ok(json!({"object":"hermes.room_member.grant.revocation","revoked":true}))
    }
    pub fn close_run(
        &self,
        authorization: &str,
        body: &Value,
        now: f64,
        find_or_close: impl FnOnce(&RoomGrantClaims, &str) -> Result<Option<String>, Failure>,
    ) -> Reply {
        let claims = self.room_run_claims(authorization, "stop", now)?;
        let invalid = (400, "invalid_room_run_close");
        if body.as_object().is_none_or(|o| o.len() != 2) || !identifier(&body["task_id"]) {
            return Err(invalid);
        }
        let task = body["task_id"].as_str().ok_or(invalid)?;
        let generation = body["execution_generation"]
            .as_i64()
            .filter(|v| *v > 0)
            .ok_or(invalid)?;
        let found = find_or_close(
            &store_claims(&claims)?,
            &format!("room:{task}:{generation}"),
        )?;
        let mut reply = json!({"object":"hermes.room_member.run_close","closed":found.is_none()});
        if let Some(run) = found {
            reply["run_id"] = json!(run)
        }
        Ok(reply)
    }
}

crate::native::failure::named! {
    RoomGrantReauthorizationRequired: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ExecutionPolicy {
        policy_digest || "",
    }
}

crate::native::inputs::required! {
    Claims {
        expires_at,
        permissions,
        target_install_id,
        target_profile,
    }
    Endpoint {
        available,
    }
    ExecutionPolicy {
        policy_digest,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Body {
        execution_generation,
        grant_id,
        task_id,
        ttl_seconds => 3600,
    }
    Claims {
        execution_policy_digest || "",
    }
}
