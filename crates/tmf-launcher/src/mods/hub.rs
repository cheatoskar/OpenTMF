//! The TM Horizon hub index as the built-in plugin source (docs/PLUGIN-API.md 11.2): one signed envelope at
//! `https://hub.tm-horizon.com/v1/index.json`; the `opentmf` block of its payload is our own index format.
//!
//! Ported from TM Horizon `apps/launcher/src-tauri/src/hubindex.rs` (`verify`, `accept`, `parse_iso`): Ed25519
//! `verify_strict` over `"tmhub-index-v1\n"` + the decoded payload with a pinned key, only then the payload is parsed;
//! the seq of the last accepted index refuses older ones. Deviations: the envelope's `keyId` must name the pinned key
//! that verifies (theirs tries every pinned key), an expired index is refused (theirs only warns), and the rollback
//! state is the last seq per key id (theirs keeps the whole last index).

use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::index::{self, Offer};
use super::package;

/// How the Mods page and messages name this source.
pub const HUB_NAME: &str = "TM Horizon hub";
pub const HUB_INDEX_URL: &str = "https://hub.tm-horizon.com/v1/index.json";
/// Production hub key, raw Ed25519 in base64; key id 30e908dace1ecba8. Pinned: keys are never fetched at runtime.
pub const HUB_KEY: &str = "yZMyZ/lPyU+7rKCuDHFSxCqGmOcgqU/YBOt+jBgmgjI=";
/// Icons of hub entries: only from here.
pub const ICON_PREFIX: &str = "https://hub.tm-horizon.com/files/";

pub const MAX_INDEX: u64 = 16 << 20;
const SIG_PREFIX: &[u8] = b"tmhub-index-v1\n";
pub const STATE_FILE: &str = "hub-state.json";

/// Where the hub index comes from and which keys sign it. Tests use a `file://` URL and a key made in the test.
#[derive(Clone, Debug)]
pub struct HubSource {
    pub url: String,
    pub keys: Vec<String>,
}

impl HubSource {
    pub fn production() -> Self {
        HubSource { url: HUB_INDEX_URL.into(), keys: vec![HUB_KEY.into()] }
    }
}

#[derive(Debug)]
pub struct Verified {
    pub payload: Value,
    pub key_id: String,
    pub seq: u64,
}

pub fn key_id_of(raw: &[u8]) -> String {
    tmf_update::sums::hex(&Sha256::digest(raw)[..8])
}

fn decode_key(b64: &str) -> Option<VerifyingKey> {
    let raw: [u8; 32] = STANDARD.decode(b64.trim()).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&raw).ok()
}

/// Checks envelope, key id, signature and expiry; the payload is parsed only after the signature matched.
pub fn verify(doc: &[u8], keys: &[String], now: i64) -> Result<Verified, String> {
    if doc.len() as u64 > MAX_INDEX {
        return Err("the hub index is too large".into());
    }
    let env: Value = serde_json::from_slice(doc).map_err(|e| format!("not a hub index ({e})"))?;
    let field = |k: &str| env.get(k).and_then(Value::as_str).unwrap_or("");
    if field("format") != "tmhub-signed-index" || env.get("v").and_then(Value::as_u64) != Some(1) || field("alg") != "ed25519" {
        return Err("unsupported hub index format".into());
    }
    let payload = STANDARD.decode(field("payload").trim()).map_err(|_| "the hub index payload is not base64")?;
    let sig = STANDARD.decode(field("sig").trim()).map_err(|_| "the hub index signature is not base64")?;
    let sig = Signature::from_slice(&sig).map_err(|_| "bad hub index signature")?;
    let key_id = field("keyId");
    let key = keys
        .iter()
        .filter_map(|k| decode_key(k))
        .find(|k| key_id_of(k.as_bytes()) == key_id)
        .ok_or_else(|| format!("the hub index names key \"{}\", which is not a trusted key", key_id.chars().take(32).collect::<String>()))?;
    let mut msg = SIG_PREFIX.to_vec();
    msg.extend_from_slice(&payload);
    key.verify_strict(&msg, &sig).map_err(|_| "the hub index signature does not match; refused")?;

    let payload: Value = serde_json::from_slice(&payload).map_err(|e| format!("bad hub index payload ({e})"))?;
    if payload.get("format").and_then(Value::as_str) != Some("tmhub-index") || payload.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err("unsupported hub index version".into());
    }
    let seq = payload.get("seq").and_then(Value::as_u64).ok_or("the hub index has no seq")?;
    let expires_text = payload.get("expires").and_then(Value::as_str).unwrap_or("");
    let expires = parse_iso(expires_text).ok_or("the hub index has no valid expiry")?;
    if expires < now {
        return Err(format!("the hub index expired at {expires_text}; refused"));
    }
    Ok(Verified { payload, key_id: key_id.to_string(), seq })
}

/// The last accepted index: key id, seq, and the product ids of its `opentmf` block (only the hub may offer them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HubState {
    pub key_id: String,
    pub seq: u64,
    pub ids: Vec<String>,
}

impl HubState {
    pub fn load(path: &Path) -> HubState {
        let Some(v) = package::read_capped(path, 1 << 20).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
            return HubState::default();
        };
        HubState {
            key_id: v.get("key_id").and_then(Value::as_str).unwrap_or("").to_string(),
            seq: v.get("seq").and_then(Value::as_u64).unwrap_or(0),
            ids: v
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).filter(|i| package::valid_id(i)).map(str::to_string).collect())
                .unwrap_or_default(),
        }
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&json!({ "key_id": self.key_id, "seq": self.seq, "ids": self.ids })).unwrap_or_default();
        super::profile::write_atomic(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// A verified index that is not older than the last accepted one (same key), with its offers for `platform`. A payload
/// without an `opentmf` block has no offers. With `state`, the new seq and ids are stored.
pub fn accept(doc: &[u8], src: &HubSource, state: Option<&Path>, platform: &str, now: i64) -> Result<(Vec<Offer>, Vec<String>), String> {
    let v = verify(doc, &src.keys, now)?;
    let old = state.map(HubState::load).unwrap_or_default();
    if old.key_id == v.key_id && v.seq < old.seq {
        return Err(format!("the hub index is older than the one already seen (seq {} < {}); refused", v.seq, old.seq));
    }
    let (offers, ids) = match v.payload.get("opentmf") {
        None | Some(Value::Null) => (Vec::new(), Vec::new()),
        Some(block) => {
            let offers = index::read_index_doc(block, &src.url, platform).map_err(|e| format!("opentmf block: {e}"))?;
            let ids = block
                .get("products")
                .and_then(Value::as_object)
                .map(|m| m.keys().filter(|k| package::valid_id(k)).cloned().collect())
                .unwrap_or_default();
            (offers, ids)
        }
    };
    if let Some(p) = state {
        HubState { key_id: v.key_id, seq: v.seq, ids: ids.clone() }.save(p)?;
    }
    Ok((offers, ids))
}

/// Seconds since 1970 of `YYYY-MM-DDTHH:MM:SS[.fff]Z` (UTC).
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// An icon link the launcher may load: a hub entry's icon on the hub's file path.
pub fn icon_allowed(offer: &Offer, hub_url: &str) -> bool {
    picture_allowed(offer, &offer.icon_link, hub_url)
}

/// The same for its banner.
pub fn banner_allowed(offer: &Offer, hub_url: &str) -> bool {
    picture_allowed(offer, &offer.banner_link, hub_url)
}

fn picture_allowed(offer: &Offer, l: &str, hub_url: &str) -> bool {
    offer.source == hub_url
        && l.len() > ICON_PREFIX.len()
        && l.len() <= 512
        && l[..ICON_PREFIX.len()].eq_ignore_ascii_case(ICON_PREFIX)
        && !l.contains("..")
        && l[ICON_PREFIX.len()..].bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    pub const NOW: i64 = 1_797_811_200; // 2026-12-21T00:00:00Z

    pub fn test_key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    pub fn public_b64(k: &SigningKey) -> String {
        STANDARD.encode(k.verifying_key().as_bytes())
    }

    pub fn source_for(k: &SigningKey, url: &str) -> HubSource {
        HubSource { url: url.into(), keys: vec![public_b64(k)] }
    }

    pub fn iso(secs: i64) -> String {
        let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", rem / 3600, rem % 3600 / 60, rem % 60)
    }

    /// A hub payload as the hub builds it (`apps/server/src/services/hubindex.ts`), with `opentmf` when given.
    pub fn payload(seq: u64, expires: i64, opentmf: Option<Value>) -> Value {
        let mut p = json!({
            "format": "tmhub-index", "schemaVersion": 1, "hub": "https://hub.tm-horizon.com/", "generated": iso(expires - 7 * 86400),
            "seq": seq, "expires": iso(expires), "projects": [], "withdrawn": [], "servers": [], "revoked": [],
        });
        if let Some(o) = opentmf {
            p["opentmf"] = o;
        }
        p
    }

    /// Envelope as `apps/server/src/index/sign.ts` writes it.
    pub fn envelope(k: &SigningKey, payload: &Value) -> Vec<u8> {
        let bytes = serde_json::to_vec(payload).unwrap();
        let mut msg = SIG_PREFIX.to_vec();
        msg.extend_from_slice(&bytes);
        let sig = k.sign(&msg);
        serde_json::to_vec(&json!({
            "format": "tmhub-signed-index", "v": 1, "alg": "ed25519", "keyId": key_id_of(k.verifying_key().as_bytes()),
            "payload": STANDARD.encode(&bytes), "sig": STANDARD.encode(sig.to_bytes()),
        }))
        .unwrap()
    }

    fn block() -> Value {
        json!({ "api": 1, "game": "OpenTMF", "products": { "wr-hunter": {
            "name": "WR Hunter", "author": "TM Horizon authors", "type": "modification", "kind": "native",
            "description": "World record times.", "icon_link": "https://hub.tm-horizon.com/files/images/abc.png",
            "banner_link": "https://hub.tm-horizon.com/files/images/wide.jpg",
            "homepage": "https://github.com/cheatoskar/horizon-client", "source": "tm-horizon/horizon-client",
            "versions": {
                "0.4.0+windows-x64": { "platform": "windows-x64", "abi": 1, "min_host": "0.4.0", "executable": "plugin.json",
                    "dependencies": [], "download_link": "https://github.com/cheatoskar/horizon-client/releases/download/v0.4.0/wr-hunter-0.4.0-windows-x64.zip",
                    "hash_sha256": "ab".repeat(32), "size": 123456, "changelog": "First.", "tag": "v0.4.0",
                    "published": "2026-12-20T10:00:00Z", "future_field": {"x": 1} },
                "0.4.0+android-arm64": { "platform": "android-arm64", "abi": 1, "executable": "plugin.json", "dependencies": [],
                    "download_link": "https://github.com/cheatoskar/horizon-client/releases/download/v0.4.0/wr-hunter-0.4.0-android-arm64.zip",
                    "hash_sha256": "cd".repeat(32), "size": 1, "changelog": "", "tag": "v0.4.0", "published": "2026-12-20T10:00:00Z" }
            } } } })
    }

    fn keys(k: &SigningKey) -> Vec<String> {
        vec![public_b64(k)]
    }

    #[test]
    fn production_key_id_matches_the_hub() {
        let k = decode_key(HUB_KEY).unwrap();
        assert_eq!(key_id_of(k.as_bytes()), "30e908dace1ecba8");
    }

    #[test]
    fn valid_envelope_with_opentmf_block() {
        let k = test_key(7);
        let doc = envelope(&k, &payload(5, NOW + 86400, Some(block())));
        let v = verify(&doc, &keys(&k), NOW).unwrap();
        assert_eq!(v.seq, 5);
        assert_eq!(v.key_id, key_id_of(k.verifying_key().as_bytes()));
        let src = source_for(&k, HUB_INDEX_URL);
        let (offers, ids) = accept(&doc, &src, None, "windows-x64", NOW).unwrap();
        assert_eq!(ids, ["wr-hunter"]);
        let o = &offers[0];
        assert_eq!((o.id.as_str(), o.version_text.as_str(), o.platform.as_str()), ("wr-hunter", "0.4.0", "windows-x64"));
        assert_eq!(o.min_host.as_ref().unwrap().to_string(), "0.4.0");
        assert_eq!(o.source, HUB_INDEX_URL);
        assert!(icon_allowed(o, HUB_INDEX_URL) && banner_allowed(o, HUB_INDEX_URL));
        assert_eq!(o.published, parse_iso("2026-12-20T10:00:00Z"));
        let elsewhere = Offer { banner_link: "https://evil.example/files/a.png".into(), ..o.clone() };
        assert!(!banner_allowed(&elsewhere, HUB_INDEX_URL) && !banner_allowed(o, "https://other.example/index.json"));
        let none = Offer { banner_link: String::new(), ..o.clone() };
        assert!(!banner_allowed(&none, HUB_INDEX_URL), "most entries have none");
        let (android, _) = accept(&doc, &src, None, "android-arm64", NOW).unwrap();
        assert_eq!(android[0].platform, "android-arm64");
        assert!(accept(&doc, &src, None, "linux-x64", NOW).unwrap().0.is_empty());
    }

    #[test]
    fn a_payload_without_opentmf_has_no_mods() {
        let k = test_key(7);
        let doc = envelope(&k, &payload(5, NOW + 86400, None));
        let (offers, ids) = accept(&doc, &source_for(&k, HUB_INDEX_URL), None, "windows-x64", NOW).unwrap();
        assert!(offers.is_empty() && ids.is_empty());
    }

    #[test]
    fn wrong_signature_is_refused() {
        let k = test_key(7);
        let mut env: Value = serde_json::from_slice(&envelope(&k, &payload(5, NOW + 86400, Some(block())))).unwrap();
        let other = envelope(&k, &payload(6, NOW + 86400, Some(block())));
        let other: Value = serde_json::from_slice(&other).unwrap();
        env["sig"] = other["sig"].clone();
        let e = verify(&serde_json::to_vec(&env).unwrap(), &keys(&k), NOW).unwrap_err();
        assert!(e.contains("signature does not match"), "{e}");
        // Signed by another key that claims the trusted key id.
        let mallory = test_key(9);
        let mut env: Value = serde_json::from_slice(&envelope(&mallory, &payload(5, NOW + 86400, None))).unwrap();
        env["keyId"] = key_id_of(k.verifying_key().as_bytes()).into();
        assert!(verify(&serde_json::to_vec(&env).unwrap(), &keys(&k), NOW).unwrap_err().contains("signature does not match"));
    }

    #[test]
    fn wrong_key_id_is_refused() {
        let k = test_key(7);
        let mut env: Value = serde_json::from_slice(&envelope(&k, &payload(5, NOW + 86400, None))).unwrap();
        env["keyId"] = "0000000000000000".into();
        let e = verify(&serde_json::to_vec(&env).unwrap(), &keys(&k), NOW).unwrap_err();
        assert!(e.contains("not a trusted key"), "{e}");
        // A correctly signed index of an unpinned key.
        let other = test_key(8);
        assert!(verify(&envelope(&other, &payload(5, NOW + 86400, None)), &keys(&k), NOW).unwrap_err().contains("not a trusted key"));
        assert!(verify(&envelope(&k, &payload(5, NOW + 86400, None)), &[], NOW).is_err(), "no pinned key, nothing accepted");
    }

    #[test]
    fn lower_seq_is_refused_and_the_state_is_kept() {
        let t = crate::mods::install::tests::Temp::new("hubseq");
        let state = t.0.join(STATE_FILE);
        let k = test_key(7);
        let src = source_for(&k, HUB_INDEX_URL);
        accept(&envelope(&k, &payload(10, NOW + 86400, Some(block()))), &src, Some(&state), "windows-x64", NOW).unwrap();
        assert_eq!(HubState::load(&state).seq, 10);
        assert_eq!(HubState::load(&state).ids, ["wr-hunter"]);
        let e = accept(&envelope(&k, &payload(9, NOW + 86400, None)), &src, Some(&state), "windows-x64", NOW).unwrap_err();
        assert!(e.contains("seq 9 < 10"), "{e}");
        assert_eq!(HubState::load(&state).seq, 10, "a refused index changes nothing");
        accept(&envelope(&k, &payload(10, NOW + 86400, Some(block()))), &src, Some(&state), "windows-x64", NOW).unwrap();
        accept(&envelope(&k, &payload(11, NOW + 86400, None)), &src, Some(&state), "windows-x64", NOW).unwrap();
        assert_eq!(HubState::load(&state), HubState { key_id: key_id_of(k.verifying_key().as_bytes()), seq: 11, ids: vec![] });
        // A new hub key starts its own sequence.
        let k2 = test_key(8);
        let src2 = HubSource { url: HUB_INDEX_URL.into(), keys: vec![public_b64(&k), public_b64(&k2)] };
        accept(&envelope(&k2, &payload(1, NOW + 86400, None)), &src2, Some(&state), "windows-x64", NOW).unwrap();
        assert_eq!(HubState::load(&state).seq, 1);
    }

    #[test]
    fn expired_index_is_refused() {
        let k = test_key(7);
        let e = verify(&envelope(&k, &payload(5, NOW - 1, None)), &keys(&k), NOW).unwrap_err();
        assert!(e.contains("expired"), "{e}");
        assert!(verify(&envelope(&k, &payload(5, NOW, None)), &keys(&k), NOW).is_ok(), "valid up to the second it expires");
        let mut p = payload(5, NOW + 86400, None);
        p["expires"] = "soon".into();
        assert!(verify(&envelope(&k, &p), &keys(&k), NOW).unwrap_err().contains("expiry"));
    }

    #[test]
    fn payload_changed_after_signing_is_refused() {
        let k = test_key(7);
        let mut env: Value = serde_json::from_slice(&envelope(&k, &payload(5, NOW + 86400, Some(block())))).unwrap();
        let mut p = payload(5, NOW + 86400, Some(block()));
        p["opentmf"]["products"]["wr-hunter"]["versions"]["0.4.0+windows-x64"]["download_link"] =
            "https://github.com/evil/x/releases/download/v1/x.zip".into();
        env["payload"] = STANDARD.encode(serde_json::to_vec(&p).unwrap()).into();
        assert!(verify(&serde_json::to_vec(&env).unwrap(), &keys(&k), NOW).unwrap_err().contains("signature does not match"));
        // Same JSON, other bytes (whitespace): the signature covers the bytes, not the meaning.
        let mut env: Value = serde_json::from_slice(&envelope(&k, &payload(5, NOW + 86400, None))).unwrap();
        let pretty = serde_json::to_vec_pretty(&payload(5, NOW + 86400, None)).unwrap();
        env["payload"] = STANDARD.encode(pretty).into();
        assert!(verify(&serde_json::to_vec(&env).unwrap(), &keys(&k), NOW).is_err());
    }

    #[test]
    fn malformed_envelopes_are_refused() {
        let k = test_key(7);
        let good: Value = serde_json::from_slice(&envelope(&k, &payload(5, NOW + 86400, None))).unwrap();
        for (key, val) in [("format", json!("x")), ("v", json!(2)), ("alg", json!("rsa")), ("payload", json!("***")), ("sig", json!("AAAA"))] {
            let mut env = good.clone();
            env[key] = val;
            assert!(verify(&serde_json::to_vec(&env).unwrap(), &keys(&k), NOW).is_err(), "{key}");
        }
        assert!(verify(b"{}", &keys(&k), NOW).is_err());
        assert!(verify(b"nope", &keys(&k), NOW).is_err());
        let mut p = payload(5, NOW + 86400, None);
        p["schemaVersion"] = 2.into();
        assert!(verify(&envelope(&k, &p), &keys(&k), NOW).unwrap_err().contains("version"));
    }

    /// A saved copy of the live index (`TMF_HUB_LIVE_FILE`) verifies with the pinned production key.
    #[test]
    #[ignore = "needs a saved copy of https://hub.tm-horizon.com/v1/index.json (TMF_HUB_LIVE_FILE)"]
    fn live_envelope_verifies_with_the_production_key() {
        let path = std::env::var_os("TMF_HUB_LIVE_FILE").expect("TMF_HUB_LIVE_FILE");
        let doc = std::fs::read(path).unwrap();
        let v = verify(&doc, &HubSource::production().keys, now_secs()).unwrap();
        let (offers, ids) = accept(&doc, &HubSource::production(), None, super::super::package::platform_key(), now_secs()).unwrap();
        println!("seq {} key {} opentmf block: {} ({} ids, {} offers)", v.seq, v.key_id, v.payload.get("opentmf").is_some(), ids.len(), offers.len());
    }

    #[test]
    fn iso_times() {
        assert_eq!(parse_iso("2026-12-21T00:00:00Z"), Some(NOW));
        assert_eq!(parse_iso("2026-12-28T01:32:11.972Z"), Some(NOW + 7 * 86400 + 3600 + 32 * 60 + 11));
        assert_eq!(parse_iso(&iso(NOW + 12345)), Some(NOW + 12345));
        assert!(parse_iso("2026-13-01T00:00:00Z").is_none());
        assert!(parse_iso("yesterday").is_none());
    }

    #[test]
    fn icon_links_only_from_the_hub_files() {
        let k = test_key(7);
        let doc = envelope(&k, &payload(5, NOW + 86400, Some(block())));
        let (offers, _) = accept(&doc, &source_for(&k, HUB_INDEX_URL), None, "windows-x64", NOW).unwrap();
        let mut o = offers[0].clone();
        assert!(icon_allowed(&o, HUB_INDEX_URL));
        for bad in [
            "https://evil.example/files/a.png",
            "https://hub.tm-horizon.com/v1/a.png",
            "https://hub.tm-horizon.com/files/../v1/index.json",
            "http://hub.tm-horizon.com/files/a.png",
            "https://hub.tm-horizon.com.evil.example/files/a.png",
            "https://hub.tm-horizon.com/files/a.png?x=1",
            "https://hub.tm-horizon.com/files/",
        ] {
            o.icon_link = bad.into();
            assert!(!icon_allowed(&o, HUB_INDEX_URL), "{bad}");
        }
        o.icon_link = "https://hub.tm-horizon.com/files/images/abc.png".into();
        o.source = "https://index.example/i.json".into();
        assert!(!icon_allowed(&o, HUB_INDEX_URL), "a foreign index gets no icons");
    }
}
