//! A passkey made of software, which can also misbehave in the ways an attacker's would.

use std::cell::{Cell, RefCell};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ciborium::Value;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::json;
use sha2::{Digest, Sha256};

const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
const BACKED_UP: u8 = 0x08 | 0x10;
const HAS_CREDENTIAL: u8 = 0x40;

pub struct Authenticator {
    pub origin: String,
    pub rp_id: String,
    pub verifies: bool,
    pub signs_honestly: bool,
    pub counter: Cell<u32>,
    key: SigningKey,
    id: Vec<u8>,
    user: RefCell<Vec<u8>>,
}

impl Authenticator {
    pub fn new() -> Self {
        Self {
            origin: "https://escrow.example.com".into(),
            rp_id: "escrow.example.com".into(),
            verifies: true,
            signs_honestly: true,
            counter: Cell::new(0),
            key: SigningKey::from_slice(&crate::crypto::random::<32>().unwrap()).unwrap(),
            id: crate::crypto::random::<32>().unwrap().to_vec(),
            user: RefCell::default(),
        }
    }

    /// `navigator.credentials.create`
    pub fn create(&self, options: &serde_json::Value) -> serde_json::Value {
        let user = B64.decode(options["user"]["id"].as_str().unwrap()).unwrap();
        self.user.replace(user);

        let point = self.key.verifying_key().to_sec1_point(false);
        let public_key = cbor(vec![
            (1.into(), 2.into()),
            (3.into(), (-7).into()),
            ((-1).into(), 1.into()),
            ((-2).into(), Value::Bytes(point.x().unwrap().to_vec())),
            ((-3).into(), Value::Bytes(point.y().unwrap().to_vec())),
        ]);
        let mut data = self.data(HAS_CREDENTIAL);
        data.extend([0; 16]);
        data.extend((self.id.len() as u16).to_be_bytes());
        data.extend(&self.id);
        data.extend(public_key);
        let attestation = cbor(vec![
            ("fmt".into(), "none".into()),
            ("attStmt".into(), Value::Map(vec![])),
            ("authData".into(), Value::Bytes(data)),
        ]);
        self.credential(json!({
            "attestationObject": B64.encode(attestation),
            "clientDataJSON": B64.encode(self.client("webauthn.create", options)),
            "transports": ["internal"],
        }))
    }

    /// `navigator.credentials.get`
    pub fn get(&self, options: &serde_json::Value) -> serde_json::Value {
        self.counter.set(self.counter.get() + 1);
        let data = self.data(0);
        let client = self.client("webauthn.get", options);
        let mut signed = data.clone();
        signed.extend(Sha256::digest(&client));
        if !self.signs_honestly {
            signed[0] ^= 1;
        }
        let signature: Signature = self.key.sign(&signed);
        self.credential(json!({
            "authenticatorData": B64.encode(data),
            "clientDataJSON": B64.encode(client),
            "signature": B64.encode(signature.to_der()),
            "userHandle": B64.encode(&*self.user.borrow()),
        }))
    }

    fn credential(&self, response: serde_json::Value) -> serde_json::Value {
        let id = B64.encode(&self.id);
        json!({
            "id": id, "rawId": id, "type": "public-key",
            "response": response, "clientExtensionResults": {},
        })
    }

    fn client(&self, kind: &str, options: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "type": kind,
            "challenge": options["challenge"],
            "origin": self.origin,
            "crossOrigin": false,
        }))
        .unwrap()
    }

    fn data(&self, flags: u8) -> Vec<u8> {
        let verified = if self.verifies { VERIFIED } else { 0 };
        let mut data = Sha256::digest(&self.rp_id).to_vec();
        data.push(PRESENT | BACKED_UP | verified | flags);
        data.extend(self.counter.get().to_be_bytes());
        data
    }
}

fn cbor(entries: Vec<(Value, Value)>) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(&Value::Map(entries), &mut out).unwrap();
    out
}
