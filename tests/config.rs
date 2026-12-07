//! Config fail-fast: env wajib kosong = error di boot. Test memakai reader
//! tiruan (map), bukan env proses — mengutak-atik `std::env` racy antar test.

use belimbing::config::Config;

/// Map sederhana sebagai sumber env tiruan; nilai kosong = tidak diset
/// (meniru semantik `pomace::config::optional_env`).
fn env_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    let owned: Vec<(String, Option<String>)> = pairs
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                },
            )
        })
        .collect();
    move |key| {
        owned
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.clone())
    }
}

#[test]
fn database_url_wajib() {
    let err = Config::from_reader(env_of(&[])).expect_err("DATABASE_URL kosong harus gagal");
    assert_eq!(err.key, "DATABASE_URL");
}

#[test]
fn bind_default_4006_dan_nats_opsional() {
    let cfg = Config::from_reader(env_of(&[(
        "DATABASE_URL",
        "postgres://belimbing:belimbing@localhost:5439/belimbing_dev",
    )]))
    .expect("config minimal valid");
    assert_eq!(cfg.bind, "127.0.0.1:4006");
    assert!(cfg.iam.is_none());
    assert!(cfg.nats_url.is_none());
}

#[test]
fn iam_setengah_config_gagal() {
    let err = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("IAM_URL", "http://localhost:8080"),
    ]))
    .expect_err("IAM_URL tanpa JWKS harus gagal");
    assert_eq!(err.key, "IAM_URL/IAM_JWKS_URL");
}

#[test]
fn audience_default_belimbing() {
    let cfg = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("IAM_URL", "http://localhost:8080"),
        (
            "IAM_JWKS_URL",
            "http://localhost:8080/.well-known/jwks.json",
        ),
    ]))
    .expect("config IAM valid");
    let iam = cfg.iam.expect("iam terisi");
    assert_eq!(iam.jwt_audience.as_deref(), Some("belimbing"));
    assert_eq!(iam.mutating_roles, vec!["admin", "superadmin"]);
}

#[test]
fn mutating_roles_bintang_semua() {
    let cfg = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("IAM_URL", "http://localhost:8080"),
        (
            "IAM_JWKS_URL",
            "http://localhost:8080/.well-known/jwks.json",
        ),
        ("MUTATING_ROLES", "*"),
    ]))
    .expect("config IAM valid");
    let iam = cfg.iam.expect("iam terisi");
    assert_eq!(iam.mutating_roles, vec!["*"]);
}
