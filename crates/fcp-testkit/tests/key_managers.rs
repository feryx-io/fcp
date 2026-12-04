//! The key-manager stand-ins (`docs/KEY_MANAGEMENT.md` K0), called as FCP
//! will call them. GCP: over HTTP in the shapes Google documents. AWS:
//! through AWS's own SDK, so the wire format is the SDK's and not a guess.

use aws_sdk_kms::error::ProvideErrorMetadata;
use aws_sdk_kms::primitives::Blob;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use fcp_testkit::key_managers::{crc32c, KeyOp, StandInAws, StandInGcp, VersionState};
use serde_json::{json, Value};

// ──────────────────────────────── GCP ────────────────────────────────

const SA: &str = "fcp-node@proj-a.iam.gserviceaccount.com";

async fn gcp_post(gcp: &StandInGcp, token: Option<&str>, path: &str, body: Value) -> (u16, Value) {
    let mut req = reqwest::Client::new()
        .post(format!("{}/v1/{path}", gcp.url()))
        .json(&body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let r = req.send().await.unwrap();
    (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
}

async fn gcp_get(gcp: &StandInGcp, token: &str, path: &str) -> (u16, Value) {
    let r = reqwest::Client::new()
        .get(format!("{}/v1/{path}", gcp.url()))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
}

fn status(v: &Value) -> &str {
    v["error"]["status"].as_str().unwrap_or("")
}

async fn encrypt(gcp: &StandInGcp, token: &str, key: &str, plaintext: &[u8]) -> (u16, Value) {
    gcp_post(
        gcp,
        Some(token),
        &format!("{key}:encrypt"),
        json!({"plaintext": B64.encode(plaintext), "plaintextCrc32c": crc32c(plaintext).to_string()}),
    )
    .await
}

async fn decrypt(gcp: &StandInGcp, token: &str, key: &str, ciphertext: &str) -> (u16, Value) {
    gcp_post(
        gcp,
        Some(token),
        &format!("{key}:decrypt"),
        json!({"ciphertext": ciphertext}),
    )
    .await
}

#[tokio::test]
async fn gcp_kms_wraps_and_unwraps_for_a_granted_principal() {
    let gcp = StandInGcp::start().await.unwrap();
    let key = gcp.create_key("proj-a", "global", "fcp", "kek");
    gcp.grant(SA, &key, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    let token = gcp.token_for(SA);

    let dek = [7u8; 32];
    let (code, enc) = encrypt(&gcp, &token, &key, &dek).await;
    assert_eq!(code, 200, "{enc}");
    assert_eq!(enc["name"], format!("{key}/cryptoKeyVersions/1"));
    assert_eq!(enc["verifiedPlaintextCrc32c"], true);
    assert_eq!(enc["verifiedAdditionalAuthenticatedDataCrc32c"], false);
    let ct = enc["ciphertext"].as_str().unwrap();
    let ct_bytes = B64.decode(ct).unwrap();
    assert_eq!(enc["ciphertextCrc32c"], crc32c(&ct_bytes).to_string());
    assert!(
        !ct_bytes.windows(32).any(|w| w == dek),
        "the plaintext must not be in the ciphertext"
    );

    let (code, dec) = decrypt(&gcp, &token, &key, ct).await;
    assert_eq!(code, 200, "{dec}");
    assert_eq!(B64.decode(dec["plaintext"].as_str().unwrap()).unwrap(), dek);
    assert_eq!(dec["usedPrimary"], true);
    assert_eq!(dec["plaintextCrc32c"], crc32c(&dek).to_string());

    // A wrong checksum is refused before anything is encrypted.
    let (code, bad) = gcp_post(
        &gcp,
        Some(&token),
        &format!("{key}:encrypt"),
        json!({"plaintext": B64.encode(dek), "plaintextCrc32c": "1"}),
    )
    .await;
    assert_eq!((code, status(&bad)), (400, "INVALID_ARGUMENT"));

    // Associated data binds: the same AAD opens, another does not.
    let aad = B64.encode(b"fcp:dek");
    let (_, enc) = gcp_post(
        &gcp,
        Some(&token),
        &format!("{key}:encrypt"),
        json!({"plaintext": B64.encode(dek), "additionalAuthenticatedData": aad}),
    )
    .await;
    let ct = enc["ciphertext"].as_str().unwrap();
    let (code, _) = gcp_post(
        &gcp,
        Some(&token),
        &format!("{key}:decrypt"),
        json!({"ciphertext": ct, "additionalAuthenticatedData": aad}),
    )
    .await;
    assert_eq!(code, 200);
    let (code, bad) = decrypt(&gcp, &token, &key, ct).await;
    assert_eq!((code, status(&bad)), (400, "INVALID_ARGUMENT"));
}

#[tokio::test]
async fn gcp_kms_refuses_what_was_not_granted() {
    let gcp = StandInGcp::start().await.unwrap();
    let key = gcp.create_key("proj-a", "global", "fcp", "kek");
    let token = gcp.token_for(SA);

    // No token at all.
    let (code, v) = gcp_post(
        &gcp,
        None,
        &format!("{key}:encrypt"),
        json!({"plaintext": "AA=="}),
    )
    .await;
    assert_eq!((code, status(&v)), (401, "UNAUTHENTICATED"));

    // A token, no grant: refused, and worded so a missing key looks the same.
    let (code, v) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!((code, status(&v)), (403, "PERMISSION_DENIED"));
    assert!(v["error"]["message"]
        .as_str()
        .unwrap()
        .contains("(or it may not exist)"));
    let ghost = "projects/proj-a/locations/global/keyRings/fcp/cryptoKeys/ghost";
    let (code, v) = encrypt(&gcp, &token, ghost, b"x").await;
    assert_eq!((code, status(&v)), (403, "PERMISSION_DENIED"));

    // Encrypt only: it can wrap but not unwrap.
    gcp.grant(SA, &key, &[KeyOp::Encrypt]);
    let (code, enc) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!(code, 200);
    let (code, v) = decrypt(&gcp, &token, &key, enc["ciphertext"].as_str().unwrap()).await;
    assert_eq!((code, status(&v)), (403, "PERMISSION_DENIED"));
    assert!(v["error"]["message"]
        .as_str()
        .unwrap()
        .contains("useToDecrypt"));

    // Revoked: nothing.
    gcp.revoke(SA, &key);
    let (code, _) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!(code, 403);
}

#[tokio::test]
async fn gcp_kms_rotation_keeps_old_ciphertexts_until_their_version_goes() {
    let gcp = StandInGcp::start().await.unwrap();
    let key = gcp.create_key("proj-a", "us-central1", "fcp", "kek");
    let other = gcp.create_key("proj-a", "us-central1", "fcp", "other");
    gcp.grant(SA, &key, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    gcp.grant(SA, &other, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    let token = gcp.token_for(SA);

    let (_, v1) = encrypt(&gcp, &token, &key, b"made under v1").await;
    let ct1 = v1["ciphertext"].as_str().unwrap().to_string();
    assert_eq!(gcp.rotate_key(&key), 2);
    let (_, v2) = encrypt(&gcp, &token, &key, b"made under v2").await;
    assert_eq!(v2["name"], format!("{key}/cryptoKeyVersions/2"));

    let (code, dec) = decrypt(&gcp, &token, &key, &ct1).await;
    assert_eq!(code, 200);
    assert_eq!(dec["usedPrimary"], false);
    assert_eq!(
        B64.decode(dec["plaintext"].as_str().unwrap()).unwrap(),
        b"made under v1"
    );

    // Another key cannot open it, even with every grant.
    let (code, v) = decrypt(&gcp, &token, &other, &ct1).await;
    assert_eq!((code, status(&v)), (400, "INVALID_ARGUMENT"));

    // Disabled, then destroyed: refused with the version's state.
    gcp.set_key_version(&key, 1, VersionState::Disabled);
    let (code, v) = decrypt(&gcp, &token, &key, &ct1).await;
    assert_eq!((code, status(&v)), (400, "FAILED_PRECONDITION"));
    assert!(v["error"]["message"].as_str().unwrap().contains("DISABLED"));
    gcp.set_key_version(&key, 1, VersionState::Enabled);
    assert_eq!(decrypt(&gcp, &token, &key, &ct1).await.0, 200);
    gcp.set_key_version(&key, 1, VersionState::Destroyed);
    let (code, v) = decrypt(&gcp, &token, &key, &ct1).await;
    assert_eq!((code, status(&v)), (400, "FAILED_PRECONDITION"));
    assert!(v["error"]["message"]
        .as_str()
        .unwrap()
        .contains("DESTROYED"));
    assert_eq!(
        decrypt(&gcp, &token, &key, v2["ciphertext"].as_str().unwrap())
            .await
            .0,
        200
    );

    // A disabled primary refuses to encrypt.
    gcp.set_key_version(&key, 2, VersionState::Disabled);
    let (code, v) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!((code, status(&v)), (400, "FAILED_PRECONDITION"));
}

#[tokio::test]
async fn the_metadata_server_hands_out_a_token_whose_scopes_decide() {
    let gcp = StandInGcp::start().await.unwrap();
    let key = gcp.create_key("proj-a", "global", "fcp", "kek");
    gcp.grant(SA, &key, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    let metadata = format!(
        "http://{}/computeMetadata/v1/instance/service-accounts/default",
        gcp.metadata_host()
    );
    let http = reqwest::Client::new();

    // Without the header it refuses, as GCE's does.
    gcp.set_default_account(SA, true);
    let r = http.get(format!("{metadata}/token")).send().await.unwrap();
    assert_eq!(r.status(), 403);

    let token_from_metadata = || async {
        let r = http
            .get(format!("{metadata}/token"))
            .header("Metadata-Flavor", "Google")
            .send()
            .await
            .unwrap();
        assert_eq!(r.headers()["metadata-flavor"], "Google");
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["token_type"], "Bearer");
        v["access_token"].as_str().unwrap().to_string()
    };
    let email = http
        .get(format!("{metadata}/email"))
        .header("Metadata-Flavor", "Google")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(email, SA);

    // The cloud-platform scope: KMS answers.
    let token = token_from_metadata().await;
    assert_eq!(encrypt(&gcp, &token, &key, b"x").await.0, 200);

    // A VM with the default scopes: a token, and KMS refuses it for scopes
    // however the IAM grants stand — D8's VM as up.sh makes it today.
    gcp.set_default_account(SA, false);
    let token = token_from_metadata().await;
    let (code, v) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!((code, status(&v)), (403, "PERMISSION_DENIED"));
    assert!(v["error"]["message"]
        .as_str()
        .unwrap()
        .contains("insufficient authentication scopes"));
}

#[tokio::test]
async fn gcp_secret_manager_gives_the_latest_enabled_version() {
    let gcp = StandInGcp::start().await.unwrap();
    let token = gcp.token_for(SA);
    assert_eq!(gcp.put_secret("proj-a", "admin-token", b"first"), 1);
    assert_eq!(gcp.put_secret("proj-a", "admin-token", b"second"), 2);
    let secret = "projects/proj-a/secrets/admin-token";

    // No grant.
    let (code, v) = gcp_get(&gcp, &token, &format!("{secret}/versions/latest:access")).await;
    assert_eq!((code, status(&v)), (403, "PERMISSION_DENIED"));

    gcp.grant(SA, secret, &[KeyOp::Access]);
    let (code, v) = gcp_get(&gcp, &token, &format!("{secret}/versions/latest:access")).await;
    assert_eq!(code, 200, "{v}");
    let data = B64.decode(v["payload"]["data"].as_str().unwrap()).unwrap();
    assert_eq!(data, b"second");
    assert_eq!(v["payload"]["dataCrc32c"], crc32c(b"second").to_string());
    // Names come back with the project's number, as Secret Manager's do.
    let name = v["name"].as_str().unwrap();
    assert!(
        name.starts_with("projects/1") && name.ends_with("/secrets/admin-token/versions/2"),
        "{name}"
    );

    // The number works in a request too.
    let number = name.split('/').nth(1).unwrap();
    let (code, v) = gcp_get(
        &gcp,
        &token,
        &format!("projects/{number}/secrets/admin-token/versions/1:access"),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(
        B64.decode(v["payload"]["data"].as_str().unwrap()).unwrap(),
        b"first"
    );

    // Latest skips a disabled version; the version itself is refused.
    gcp.set_secret_version("proj-a", "admin-token", 2, VersionState::Disabled);
    let (_, v) = gcp_get(&gcp, &token, &format!("{secret}/versions/latest:access")).await;
    assert_eq!(
        B64.decode(v["payload"]["data"].as_str().unwrap()).unwrap(),
        b"first"
    );
    let (code, v) = gcp_get(&gcp, &token, &format!("{secret}/versions/2:access")).await;
    assert_eq!((code, status(&v)), (400, "FAILED_PRECONDITION"));
    gcp.set_secret_version("proj-a", "admin-token", 1, VersionState::Destroyed);
    let (code, v) = gcp_get(&gcp, &token, &format!("{secret}/versions/latest:access")).await;
    assert_eq!((code, status(&v)), (404, "NOT_FOUND"));

    // A secret that does not exist, to a principal granted on that name.
    gcp.grant(SA, "projects/proj-a/secrets/nope", &[KeyOp::Access]);
    let (code, v) = gcp_get(
        &gcp,
        &token,
        "projects/proj-a/secrets/nope/versions/latest:access",
    )
    .await;
    assert_eq!((code, status(&v)), (404, "NOT_FOUND"));
}

#[tokio::test]
async fn gcp_faults_and_the_call_log() {
    let gcp = StandInGcp::start().await.unwrap();
    let key = gcp.create_key("proj-a", "global", "fcp", "kek");
    gcp.grant(SA, &key, &[KeyOp::Encrypt]);
    let token = gcp.token_for(SA);

    gcp.throttle(1);
    let (code, v) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!((code, status(&v)), (429, "RESOURCE_EXHAUSTED"));
    gcp.unavailable(1);
    let (code, v) = encrypt(&gcp, &token, &key, b"x").await;
    assert_eq!((code, status(&v)), (503, "UNAVAILABLE"));
    assert_eq!(encrypt(&gcp, &token, &key, b"x").await.0, 200);

    let calls = gcp.calls();
    assert_eq!(
        calls.iter().map(|c| c.status).collect::<Vec<_>>(),
        [429, 503, 200]
    );
    assert!(calls
        .iter()
        .all(|c| c.op == "encrypt" && c.resource == key && c.principal.as_deref() == Some(SA)));
    gcp.clear_calls();
    assert!(gcp.calls().is_empty());
}

// ──────────────────────────────── AWS ────────────────────────────────

const ROLE: &str = "fcp-node-role";

fn kms_client(aws: &StandInAws, creds: &(String, String)) -> aws_sdk_kms::Client {
    let conf = aws_sdk_kms::config::Builder::new()
        .behavior_version_latest()
        .endpoint_url(aws.url())
        .region(aws_sdk_kms::config::Region::new(aws.region().to_string()))
        .credentials_provider(aws_sdk_kms::config::Credentials::new(
            &creds.0, &creds.1, None, None, "test",
        ))
        .build();
    aws_sdk_kms::Client::from_conf(conf)
}

fn sm_client(aws: &StandInAws, creds: &(String, String)) -> aws_sdk_secretsmanager::Client {
    let conf = aws_sdk_secretsmanager::config::Builder::new()
        .behavior_version_latest()
        .endpoint_url(aws.url())
        .region(aws_sdk_secretsmanager::config::Region::new(
            aws.region().to_string(),
        ))
        .credentials_provider(aws_sdk_secretsmanager::config::Credentials::new(
            &creds.0, &creds.1, None, None, "test",
        ))
        .build();
    aws_sdk_secretsmanager::Client::from_conf(conf)
}

fn code<E: ProvideErrorMetadata>(e: E) -> String {
    e.code().unwrap_or("").to_string()
}

#[tokio::test]
async fn aws_kms_through_the_sdk_by_id_arn_and_alias() {
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(Some("fcp-kek"));
    aws.grant(ROLE, &arn, &[KeyOp::Encrypt, KeyOp::Decrypt]);
    let kms = kms_client(&aws, &aws.credentials_for(ROLE));
    let id = arn.rsplit('/').next().unwrap().to_string();
    let alias_arn = format!("arn:aws:kms:{}:123456789012:alias/fcp-kek", aws.region());

    for key_id in [
        arn.clone(),
        id.clone(),
        "alias/fcp-kek".to_string(),
        alias_arn,
    ] {
        // GenerateDataKey, as AwsKmsKek makes a DEK.
        let out = kms
            .generate_data_key()
            .key_id(&key_id)
            .key_spec(aws_sdk_kms::types::DataKeySpec::Aes256)
            .send()
            .await
            .unwrap_or_else(|e| panic!("{key_id}: {e:?}"));
        assert_eq!(out.key_id(), Some(arn.as_str()));
        let plain = out.plaintext().unwrap().as_ref().to_vec();
        assert_eq!(plain.len(), 32);
        let wrapped = out.ciphertext_blob().unwrap().clone();

        // Decrypt with the key named, and without (the blob says which).
        let back = kms
            .decrypt()
            .key_id(&key_id)
            .ciphertext_blob(wrapped.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(back.plaintext().unwrap().as_ref(), &plain[..]);
        let back = kms.decrypt().ciphertext_blob(wrapped).send().await.unwrap();
        assert_eq!(back.key_id(), Some(arn.as_str()));
        assert_eq!(back.plaintext().unwrap().as_ref(), &plain[..]);
    }

    // Encrypt an existing DEK, as a rewrap does.
    let dek = [9u8; 32];
    let out = kms
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new(dek))
        .send()
        .await
        .unwrap();
    let wrapped = out.ciphertext_blob().unwrap().clone();
    let back = kms
        .decrypt()
        .ciphertext_blob(wrapped.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(back.plaintext().unwrap().as_ref(), &dek);

    // The encryption context binds.
    let out = kms
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new(dek))
        .encryption_context("purpose", "dek")
        .send()
        .await
        .unwrap();
    let bound = out.ciphertext_blob().unwrap().clone();
    let e = kms
        .decrypt()
        .ciphertext_blob(bound.clone())
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "InvalidCiphertextException");
    kms.decrypt()
        .ciphertext_blob(bound)
        .encryption_context("purpose", "dek")
        .send()
        .await
        .unwrap();

    // Rotation: old blobs still open.
    aws.rotate_key(&arn);
    let back = kms.decrypt().ciphertext_blob(wrapped).send().await.unwrap();
    assert_eq!(back.plaintext().unwrap().as_ref(), &dek);
}

#[tokio::test]
async fn aws_kms_refusals_come_back_as_the_sdk_names_them() {
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(None);
    let other = aws.create_key(None);
    let kms = kms_client(&aws, &aws.credentials_for(ROLE));

    // Unknown credentials.
    let stranger = kms_client(&aws, &("AKIANOTKNOWN".into(), "x".into()));
    let e = stranger
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "UnrecognizedClientException");

    // No grant, then encrypt only.
    let e = kms
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "AccessDeniedException");
    aws.grant(ROLE, &arn, &[KeyOp::Encrypt]);
    let blob = kms
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap()
        .ciphertext_blob()
        .unwrap()
        .clone();
    let e = kms
        .decrypt()
        .ciphertext_blob(blob.clone())
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "AccessDeniedException");
    aws.grant(ROLE, &arn, &[KeyOp::Decrypt]);
    aws.grant(ROLE, &other, &[KeyOp::Encrypt, KeyOp::Decrypt]);

    // The wrong key named, an unknown key, a damaged blob.
    let e = kms
        .decrypt()
        .key_id(&other)
        .ciphertext_blob(blob.clone())
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "IncorrectKeyException");
    let e = kms
        .encrypt()
        .key_id("alias/nope")
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "NotFoundException");
    let mut damaged = blob.as_ref().to_vec();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    let e = kms
        .decrypt()
        .ciphertext_blob(Blob::new(damaged))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "InvalidCiphertextException");

    // Disabled, then pending deletion.
    aws.set_key_enabled(&arn, false);
    let e = kms
        .decrypt()
        .ciphertext_blob(blob.clone())
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "DisabledException");
    aws.set_key_enabled(&arn, true);
    kms.decrypt()
        .ciphertext_blob(blob.clone())
        .send()
        .await
        .unwrap();
    aws.schedule_key_deletion(&arn);
    let e = kms
        .decrypt()
        .ciphertext_blob(blob)
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "KMSInvalidStateException");

    // Revoked.
    aws.revoke(ROLE, &other);
    let e = kms
        .encrypt()
        .key_id(&other)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "AccessDeniedException");
}

#[tokio::test]
async fn aws_secrets_manager_through_the_sdk() {
    let aws = StandInAws::start().await.unwrap();
    let sm = sm_client(&aws, &aws.credentials_for(ROLE));
    let arn = aws.put_secret("fcp/admin-token", "first");
    assert_eq!(
        aws.put_secret("fcp/admin-token", "{\"token\":\"second\"}"),
        arn
    );
    let bin = aws.put_secret_binary("fcp/apns-key", b"\x00\x01binary");

    let e = sm
        .get_secret_value()
        .secret_id("fcp/admin-token")
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "AccessDeniedException");
    aws.grant(ROLE, &arn, &[KeyOp::Access]);
    aws.grant(ROLE, &bin, &[KeyOp::Access]);

    // By name, full ARN, and the ARN without its random suffix.
    let partial = arn.rsplit_once('-').unwrap().0.to_string();
    for id in ["fcp/admin-token", arn.as_str(), partial.as_str()] {
        let out = sm
            .get_secret_value()
            .secret_id(id)
            .send()
            .await
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_eq!(out.secret_string(), Some("{\"token\":\"second\"}"));
        assert_eq!(out.arn(), Some(arn.as_str()));
        assert_eq!(out.version_stages(), ["AWSCURRENT"]);
        assert!(out.created_date().is_some());
    }
    let prev = sm
        .get_secret_value()
        .secret_id("fcp/admin-token")
        .version_stage("AWSPREVIOUS")
        .send()
        .await
        .unwrap();
    assert_eq!(prev.secret_string(), Some("first"));
    let by_id = sm
        .get_secret_value()
        .secret_id("fcp/admin-token")
        .version_id(prev.version_id().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(by_id.secret_string(), Some("first"));

    let out = sm
        .get_secret_value()
        .secret_id("fcp/apns-key")
        .send()
        .await
        .unwrap();
    assert_eq!(out.secret_binary().unwrap().as_ref(), b"\x00\x01binary");
    assert!(out.secret_string().is_none());

    let e = sm
        .get_secret_value()
        .secret_id("fcp/nope")
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "ResourceNotFoundException");
    aws.delete_secret("fcp/admin-token");
    let e = sm
        .get_secret_value()
        .secret_id("fcp/admin-token")
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "InvalidRequestException");
}

#[tokio::test]
async fn the_sdk_retries_a_throttle_and_gives_up_on_a_run_of_them() {
    let aws = StandInAws::start().await.unwrap();
    let arn = aws.create_key(None);
    aws.grant(ROLE, &arn, &[KeyOp::Encrypt]);
    let kms = kms_client(&aws, &aws.credentials_for(ROLE));

    // One throttle: the SDK's standard retry gets through, and the log shows both.
    aws.throttle(1);
    kms.encrypt()
        .key_id(&arn)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap();
    let statuses: Vec<_> = aws.calls().iter().map(|c| c.status).collect();
    assert_eq!(statuses, [400, 200]);

    // More than its attempts: the throttle is the error.
    aws.clear_calls();
    aws.throttle(10);
    let e = kms
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "ThrottlingException");
    assert_eq!(
        aws.calls().len(),
        3,
        "the standard retry mode makes three attempts"
    );

    aws.throttle(0);
    aws.clear_calls();
    aws.unavailable(10);
    let e = kms
        .encrypt()
        .key_id(&arn)
        .plaintext(Blob::new([1u8]))
        .send()
        .await
        .unwrap_err();
    assert_eq!(code(e), "KMSInternalException");
    assert!(aws
        .calls()
        .iter()
        .all(|c| c.status == 500 && c.principal.as_deref() == Some(ROLE)));
}
