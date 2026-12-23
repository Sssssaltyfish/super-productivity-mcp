use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use anyhow::{Result, anyhow, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use std::io::Read;
use zeroize::Zeroizing;

pub struct Codec {
    password: Zeroizing<String>,
    cached: Vec<([u8; 16], Zeroizing<[u8; 32]>)>,
    write_salt: [u8; 16],
}
impl Codec {
    pub fn new(password: String) -> Self {
        let mut write_salt = [0; 16];
        OsRng.fill_bytes(&mut write_salt);
        Self {
            write_salt,
            password: Zeroizing::new(password),
            cached: vec![],
        }
    }
    fn cipher(&mut self, salt: [u8; 16]) -> Result<Aes256Gcm> {
        if let Some((_, k)) = self.cached.iter().find(|(s, _)| s == &salt) {
            return Ok(Aes256Gcm::new((&**k).into()));
        }
        let mut key = Zeroizing::new([0; 32]);
        let params = Params::new(65536, 3, 1, Some(32)).map_err(|_| anyhow!("argon parameters"))?;
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(self.password.as_bytes(), &salt, &mut *key)
            .map_err(|_| anyhow!("key derivation failed"))?;
        let cipher = Aes256Gcm::new((&*key).into());
        if self.cached.len() >= 4 {
            self.cached.remove(0);
        }
        self.cached.push((salt, key));
        Ok(cipher)
    }
    pub fn decode<T: serde::de::DeserializeOwned>(&mut self, wire: &[u8]) -> Result<T> {
        let body = wire
            .strip_prefix(b"pf_CE3__")
            .or_else(|| wire.strip_prefix(b"pf_E3__"))
            .ok_or_else(|| anyhow!("expected encrypted V3"))?;
        let buf = B64.decode(body)?;
        ensure!(buf.len() >= 44, "short encrypted file");
        let raw = self
            .cipher(buf[..16].try_into()?)?
            .decrypt(Nonce::from_slice(&buf[16..28]), &buf[28..])
            .map_err(|_| anyhow!("SP authentication failed"))?;
        if wire.starts_with(b"pf_E") {
            return Ok(serde_json::from_slice(&raw)?);
        }
        let compressed = B64.decode(raw)?;
        let mut plain = Vec::new();
        GzDecoder::new(&compressed[..])
            .take(64 << 20)
            .read_to_end(&mut plain)?;
        ensure!(plain.len() < 64 << 20, "snapshot too large");
        Ok(serde_json::from_slice(&plain)?)
    }
    pub fn encode(&mut self, v: &impl serde::Serialize, compress: bool) -> Result<String> {
        let raw = if compress {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
            serde_json::to_writer(&mut gzip, v)?;
            B64.encode(gzip.finish()?)
        } else {
            serde_json::to_string(v)?
        };
        let mut buf = vec![0; 28];
        buf[..16].copy_from_slice(&self.write_salt);
        OsRng.fill_bytes(&mut buf[16..]);
        let ct = self
            .cipher(buf[..16].try_into()?)?
            .encrypt(Nonce::from_slice(&buf[16..]), raw.as_bytes())
            .map_err(|_| anyhow!("encrypt failed"))?;
        buf.extend(ct);
        Ok(format!(
            "pf_{}E3__{}",
            if compress { "C" } else { "" },
            B64.encode(buf)
        ))
    }
}
