use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::Hmac;
use pbkdf2::pbkdf2;
use rand::RngCore;
use sha2::Sha256;

const PBKDF2_ITERATIONS: u32 = 210_000;
const NONCE_LEN: usize = 12;
const SALT_LEN: usize = 16;

fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    let _ = pbkdf2::<Hmac<Sha256>>(password.as_bytes(), salt, PBKDF2_ITERATIONS, &mut key);
    key
}

/// Encrypts plaintext using AES-256-GCM with a PBKDF2-HMAC-SHA256 derived key.
/// Returns `(salt_base64, nonce_and_ciphertext_base64)`.
pub fn encrypt_text(plaintext: &str, password: &str) -> Result<(String, String), String> {
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let key = derive_key(password, &salt);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| "Gagal menyiapkan kunci enkripsi")?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|_| "Gagal mengenkripsi catatan")?;

    let mut payload = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    payload.extend_from_slice(&nonce_bytes);
    payload.extend_from_slice(&ciphertext);

    Ok((B64.encode(salt), B64.encode(payload)))
}

/// Decrypts a note previously encrypted with `encrypt_text`.
pub fn decrypt_text(salt_b64: &str, payload_b64: &str, password: &str) -> Result<String, String> {
    let salt = B64
        .decode(salt_b64.trim())
        .map_err(|_| "Format salt tidak valid")?;
    let payload = B64
        .decode(payload_b64.trim())
        .map_err(|_| "Format data terenkripsi tidak valid")?;
    if payload.len() <= NONCE_LEN {
        return Err("Data terenkripsi rusak atau berasal dari format lama".into());
    }

    let (nonce_bytes, ciphertext) = payload.split_at(NONCE_LEN);
    let key = derive_key(password, &salt);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| "Gagal menyiapkan kunci dekripsi")?;
    let nonce = Nonce::from_slice(nonce_bytes);

    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| "Kata sandi salah atau data terenkripsi tidak cocok")?;
    String::from_utf8(plaintext).map_err(|_| "Isi catatan bukan teks UTF-8 yang valid".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_wrong_password() {
        let secret = "Catatan rahasia: nomor akun & ide proyek 🚀";
        let (salt, token) = encrypt_text(secret, "sandi-kuat-123").expect("encrypt");
        assert_ne!(token, secret);

        let opened = decrypt_text(&salt, &token, "sandi-kuat-123").expect("decrypt");
        assert_eq!(opened, secret);

        assert!(decrypt_text(&salt, &token, "sandi-salah").is_err());
    }
}
