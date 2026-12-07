//! Config fail-fast: env wajib kosong = proses mati di boot, bukan error di
//! tengah request pertama. Pembacaan lewat helper pomace (`pomace::config`)
//! supaya perilaku identik dengan service saudara.
//!
//! Dipisah jadi `from_reader` (murni, bisa di-test dengan map tiruan) dan
//! `from_env` (wrapper env proses) — test config tidak mengutak-atik env
//! proses karena race antar test.

use pomace::config::{ConfigError, optional_env, split_list};

/// Env IAM (`IAM_URL`, `IAM_JWKS_URL`, dst) — opsional. Kalau ada, startup
/// menyiapkan `pomace::auth::AuthState` (fetch JWKS sekali di boot) dan
/// memasang `jwt_middleware` pada route mutasi.
#[derive(Debug, Clone)]
pub struct IamConfig {
    pub iam_url: String,
    pub iam_jwks_url: String,
    pub jwt_issuer: Option<String>,
    /// App slug di sanca. Default `belimbing` — token app lain ditolak.
    pub jwt_audience: Option<String>,
    /// Role yang boleh mutasi dokumen. Default `admin,superadmin`;
    /// `["*"]` = semua role.
    pub mutating_roles: Vec<String>,
}

fn default_mutating_roles() -> Vec<String> {
    vec!["admin".into(), "superadmin".into()]
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Wajib — `DATABASE_URL` postgres dev/prod.
    pub database_url: String,
    /// `BELIMBING_BIND`, default `127.0.0.1:4006`.
    pub bind: String,
    /// IAM opsional; `None` = middleware auth belum terpasang (dev).
    pub iam: Option<IamConfig>,
    /// `NATS_URL` opsional. Diset = outbox worker di-spawn di startup;
    /// tidak diset = worker mati + warning, event tertahan di outbox.
    pub nats_url: Option<String>,
}

impl Config {
    /// Baca env → `Config`, fail-fast.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_reader(optional_env)
    }

    /// Inti pembacaan config lewat fungsi sumber `reader`.
    pub fn from_reader(reader: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let database_url = reader("DATABASE_URL").ok_or_else(|| ConfigError {
            key: "DATABASE_URL".into(),
            reason: "wajib diisi (env kosong atau tidak diset)".into(),
        })?;

        let bind = reader("BELIMBING_BIND").unwrap_or_else(|| "127.0.0.1:4006".to_string());

        // IAM_* opsional, tapi setengah config lebih berbahaya daripada
        // tidak ada: satu dari pasangan terisi dan pasangannya kosong =
        // gagal sekarang, bukan 401 membingungkan di request pertama.
        let iam = match (reader("IAM_URL"), reader("IAM_JWKS_URL")) {
            (Some(iam_url), Some(iam_jwks_url)) => {
                let mutating_roles = match reader("MUTATING_ROLES") {
                    Some(raw) => {
                        let roles = split_list(&raw);
                        if roles.is_empty() {
                            vec!["*".to_string()]
                        } else {
                            roles
                        }
                    }
                    None => default_mutating_roles(),
                };

                Some(IamConfig {
                    iam_url,
                    iam_jwks_url,
                    jwt_issuer: reader("IAM_JWT_ISSUER"),
                    // Default aud = app slug belimbing: token app lain
                    // ditolak tanpa perlu env tambahan.
                    jwt_audience: reader("IAM_JWT_AUDIENCE")
                        .or_else(|| Some("belimbing".to_string())),
                    mutating_roles,
                })
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(ConfigError {
                    key: "IAM_URL/IAM_JWKS_URL".into(),
                    reason: "satu di antara keduanya terisi, satu kosong — \
                             isi keduanya, atau keduanya kosong"
                        .into(),
                });
            }
            (None, None) => None,
        };

        let nats_url = reader("NATS_URL");

        Ok(Self {
            database_url,
            bind,
            iam,
            nats_url,
        })
    }
}

/// Rakit `pomace::auth::AuthConfig` dari config belimbing — murni, tidak
/// membaca env lagi (semua env sudah dibaca di `from_reader`).
pub fn auth_config(iam: &IamConfig) -> pomace::auth::AuthConfig {
    pomace::auth::AuthConfig {
        iam_url: iam.iam_url.clone(),
        iam_jwks_url: iam.iam_jwks_url.clone(),
        jwt_issuer: iam.jwt_issuer.clone(),
        jwt_audience: iam.jwt_audience.clone(),
        mutating_roles: iam.mutating_roles.clone(),
    }
}
