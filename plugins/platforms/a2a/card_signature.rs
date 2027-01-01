//! The host supplies a JWS verifier backed by its configured cryptographic library.
use serde_json::Value;
use std::collections::BTreeMap;
pub type TrustedSigners = BTreeMap<String, Value>;
pub fn load_trusted_signers(raw: &str) -> Result<TrustedSigners, String> {
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let jwks: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| "invalid signer configuration")?;
    let mut trusted = BTreeMap::new();
    for (i, jwk) in jwks["keys"]
        .as_array()
        .ok_or("expected JWKS keys")?
        .iter()
        .enumerate()
    {
        if !jwk.is_object() {
            return Err("invalid JWK".into());
        }
        let kid = jwk["kid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("__nokid_{i}"));
        if trusted.insert(kid, jwk.clone()).is_some() {
            return Err("duplicate signer key ID".into());
        }
    }
    Ok(trusted)
}
pub fn canonicalize(card: &Value) -> Result<Vec<u8>, String> {
    fn normalize(v: &Value) -> Result<Value, String> {
        match v {
            Value::Number(n) if n.is_f64() => Err("floating point value in agent card".into()),
            Value::Array(items) => items
                .iter()
                .map(normalize)
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Value::Object(map) => {
                let mut sorted = BTreeMap::new();
                for (k, v) in map {
                    sorted.insert(k.clone(), normalize(v)?);
                }
                Ok(Value::Object(sorted.into_iter().collect()))
            }
            _ => Ok(v.clone()),
        }
    }
    let mut payload = card.clone();
    payload
        .as_object_mut()
        .ok_or("invalid agent card")?
        .remove("signatures");
    serde_json::to_vec(&normalize(&payload)?).map_err(|e| e.to_string())
}
pub trait SignatureVerifier {
    /// Verify detached JWS over the canonical payload, using only the supplied
    /// public key and allowed asymmetric algorithms. Ignore key URLs in headers.
    fn verify(
        &self,
        protected: &str,
        signature: &str,
        payload: &[u8],
        key: &Value,
        allowed: &[&str],
    ) -> bool;
}
pub fn verify_card_signatures(
    card: &Value,
    trusted: &TrustedSigners,
    require: bool,
    verifier: &dyn SignatureVerifier,
) -> Result<bool, String> {
    let signatures = card["signatures"].as_array().filter(|a| !a.is_empty());
    if trusted.is_empty() || signatures.is_none() {
        return if require {
            Err("trusted signed agent card required".into())
        } else {
            Ok(false)
        };
    }
    let bytes = canonicalize(card)?;
    let algorithms = [
        "RS256", "RS384", "RS512", "PS256", "PS384", "PS512", "ES256", "ES256K", "ES384", "ES512",
        "EdDSA",
    ];
    for entry in signatures.into_iter().flatten() {
        let (Some(header), Some(sig)) = (entry["protected"].as_str(), entry["signature"].as_str())
        else {
            continue;
        };
        if header.is_empty() || sig.is_empty() {
            continue;
        }
        for jwk in trusted.values() {
            if verifier.verify(header, sig, &bytes, jwk, &algorithms) {
                return Ok(true);
            }
        }
    }
    Err("unverified agent card signature".into())
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        protected,
    }
}

crate::native::inputs::required! {
    Jwk {
        alg,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        keys,
    }
    Jwk {
        alg,
        kid,
    }
}
