# Post-quantum cryptography

Status: agreed 2026-12-30, every question on its recommendation (§6). Nothing here is built yet. The proxy fix (Q9) goes first, then Q0.

This document reviews every place FCP and Anvil use public-key cryptography and asks what a quantum computer able to run Shor's algorithm would break. It then plans how to make FCP safe against one, within the standards that exist today: FIPS 203 (ML-KEM), FIPS 204 (ML-DSA) and FIPS 205 (SLH-DSA), all published in August 2024.

## 1. What matters, and in what order

A quantum computer breaks the public-key algorithms that FCP uses: X25519, ECDH and ECDSA on P-256, and RSA. It does not meaningfully break the symmetric algorithms FCP uses: AES, HMAC, SHA-2 and scrypt. Grover's algorithm at most halves their key length, and AES-256 stays strong.

The two kinds of public-key use are at risk in different ways:

- **Key exchange is at risk now.** An attacker can record traffic today and decrypt it once a quantum computer exists ("harvest now, decrypt later"). Anything whose secrecy must last years is exposed today: call audio, the SDES keys that protect it, sign-in tokens, secrets sent to the admin, and backups wrapped to a public key.
- **Signatures are at risk only from when a quantum computer exists.** A forged signature is only useful while someone still checks it, and a recorded signature reveals nothing. Certificates, PASSporTs, SAML assertions and JWTs can move later, and mostly when the ecosystem around them moves.

The plan therefore does key exchange and wrapped keys first, then makes the signatures replaceable, and changes signatures only where FCP controls both ends.

## 2. What was found

### 2.1 Measured on D8 (v0.25.914), 2026-12-30

Each listener was probed with OpenSSL 3.5.7's `s_client -groups X25519MLKEM768`. That offers only the hybrid key exchange, which combines X25519 with ML-KEM-768.

| Port | Service | Hybrid key exchange |
|---|---|---|
| 5061 | call manager, SIP over TLS | **yes**: X25519MLKEM768 is negotiated, and also chosen when the client offers OpenSSL's defaults |
| 5081 | call manager, SIP over WebSocket (WSS) | **yes** |
| 5079 | SBC, SIP over TLS | **yes** |
| 8095 | WebRTC gateway, HTTPS and WSS | **yes** |
| 8443–8445 | nginx proxy in front of the gateway, admin and events server: the admin UI, the API, sign-in, provisioning, `/me` and events | **no**: the handshake fails, and only classical X25519 is negotiated |

The Rust listeners use rustls 0.23.46 with aws-lc-rs, which offers and prefers X25519MLKEM768. The proxy runs `nginx:1.27-alpine` (Alpine 3.21), whose OpenSSL 3.3 has no ML-KEM.

### 2.2 Found in the code

- **Two crypto providers, chosen per process.** rustls is linked with both `ring` and `aws-lc-rs`, and the first `install_default` in a process wins:
  - `fcp_sip::transport::ensure_crypto_provider` and `fcp-media-server` install aws-lc-rs, which has ML-KEM.
  - `fcp-admin`'s `site_link::ensure_crypto_provider` installs **ring**, which has no ML-KEM. In the admin, that covers the site link listener and every outbound HTTPS client: KMS, identity providers, PSTN providers, redirection services and S3.
  - `forge-rtmp` builds its rustls with `ring`.
  - Which provider the other binaries end up with depends on which path builds a TLS configuration first. Nothing checks it.
- **Anvil offers classical key exchange only.** `anvil-core` installs `ring` (`crates/anvil-core/src/transport.rs`). So every Anvil call's SIP over TLS uses classical X25519, and that TLS carries the SDES keys protecting the call's audio. Anvil's own HTTPS to FCP uses ring too: sign-in, `/me` and refresh tokens. FCP's 5061 would agree to the hybrid, but Anvil never offers it. **This is the largest gap: a recorded Anvil call can be decrypted later.**
- **Media.** SDES keys (`AES_CM_128_HMAC_SHA1_80` first, and the GCM suites) are only as safe as the TLS hop that carried them. Since v0.25.914 they are never accepted over UDP. DTLS-SRTP to browsers uses forge-rtp's vendored OpenSSL 3.6.2 in DTLS 1.2, and hybrid key exchange is defined only for (D)TLS 1.3. So WebRTC media keys are classical, whatever the browser offers. Inter-node conference trunks carry SDES inside mutual TLS on the fcp-sip transport, which is hybrid-capable.
- **The recovery key.** `FCP_RECOVERY_RECIPIENT` is an age **X25519** recipient (`fcp-crypto/src/recovery.rs`). It wraps the master key into `recovery_wrapped`, which is kept in Postgres and therefore in every backup. Anyone holding a backup and a quantum computer can recover the master key, and with it every sealed secret. This is a wrapped key at rest, exposed for as long as backups are kept.
- **Unaffected (symmetric):**
  - encryption at rest: AES-256-GCM data keys wrapped by a local AES key or by symmetric Cloud KMS or AWS KMS keys;
  - backup key files (age scrypt with a passphrase) and restic repositories;
  - session JWTs (HS256), webhook signatures (HMAC-SHA256) and TOTP;
  - SIP digest;
  - SNMPv3 USM;
  - SRTP's own ciphers.
- **Signatures FCP makes:**
  - the link CA and site keys, the compose CA, the cluster CA and test certificates (`rcgen`, ECDSA P-256);
  - STIR/SHAKEN PASSporTs (ES256, fixed by ATIS and the STI-GA).
- **Signatures FCP checks:**
  - OIDC tokens (RS256 and ES256, the identity provider's choice) and SAML signatures (RSA and ECDSA, the identity provider's choice);
  - APNs (ES256) and FCM service-account tokens (RS256), Apple's and Google's choice;
  - the WebPKI certificates the public listeners present (Let's Encrypt).
- **Outside FCP:** carriers' SIP over TLS (Twilio and Telnyx choose their own key exchange); Postgres and Redis, which run in plain text on a compose network and with TLS where an operator turns it on; SSH to the VMs.

## 3. The model

1. **One provider, aws-lc-rs, everywhere.**
   - Every FCP binary and Anvil installs aws-lc-rs before its first TLS configuration, from one function: `fcp_crypto::tls::install_provider()`, called first in every `main` beside `fcp_crypto::secrets::startup()`.
   - `ring` is dropped from rustls's features in the workspace and in forge-rtmp.
   - Every rustls client and server then offers and prefers X25519MLKEM768, and falls back to X25519 for a peer that cannot use it.
2. **Hybrid where we own both ends.**
   - Connections between FCP's own processes require the hybrid and refuse a classical handshake. That covers the inter-node conference trunks, the site link, `/internal/…` routes, node-to-admin settings delivery, and the call manager's legs to the SBC, conference server and voicemail server over TLS.
   - A peer we don't own (a phone, a browser, a carrier, a provider's API) is offered the hybrid and accepted without it.
   - A new setting, `tls.key_exchange` (`hybrid_preferred` by default, `hybrid_required`, `classical` for interop testing), applies to every listener and client, and can be tightened per listener.
3. **The public front door on OpenSSL 3.5 or later.** The proxy image moves to an nginx built on OpenSSL 3.5 or later, whose default groups put X25519MLKEM768 first. `ssl_ecdh_curve X25519MLKEM768:X25519:prime256v1` is set explicitly, so the order doesn't depend on the build.
4. **Media keys say how they were protected.**
   - Each leg records how its keys travelled: `sdes_hybrid_tls`, `sdes_classical_tls`, `dtls_classical` or `none`. This goes on the CDR's media details and the call quality record, and is counted in `fcp_media_key_exchange_total{kind}`.
   - A tenant can require it: a new setting, `media.srtp_requires_pq`, refuses SDES carried over classical TLS, in the same way #674 refuses it over UDP. It is off by default.
   - WebRTC stays classical until DTLS 1.3 with hybrid groups is in OpenSSL and in browsers (§5).
5. **Wrapped keys at rest use a hybrid KEM.**
   - The recovery recipient becomes hybrid ML-KEM-768 + X25519. That is age's post-quantum recipient if the Rust `age` crate supports it (checked in Q0). Otherwise it is the same construction in `fcp-crypto` on RustCrypto's `ml-kem`, written as an age stanza or a stanza of FCP's own.
   - Classical recipients are still read, so old backups can still be opened. New wrapping uses the hybrid, and `fcp-admin --check-kek` warns while the recovery copy is classical.
6. **Everything is listed, so it can be replaced.**
   - A catalog in `fcp-crypto` (`crypto_uses.rs`) lists every public-key use: what it protects, the algorithm, who chooses it, and the plan for it.
   - A test fails when code adds a provider, a key type or a signature algorithm that is not in the catalog, as the settings catalog does.
   - The table becomes part of this document, generated from the catalog.
7. **Signatures: replaceable now, changed where we control both ends.**
   - Signatures stay classical until verifiers exist. The internal CAs (link, cluster, compose) move to ML-DSA-65 once rustls with aws-lc-rs verifies ML-DSA in TLS 1.3 at a stable API, and every FCP and Anvil peer is on that release. Until then, they keep ECDSA P-256, made through one function, so the change is one place.
   - Public WebPKI certificates, STIR/SHAKEN, SAML and OIDC, APNs and FCM follow their ecosystems. The catalog says which.

## 4. Phases

- **Q0 — Measure and decide.**
  - `fcp_testkit::tls::negotiated_group(addr)`, plus a nightly check that every listener of the compose stack and the site stack negotiates X25519MLKEM768 when only the hybrid is offered. It runs against the images, so a regression like the proxy's shows up the next day.
  - The same probe in Anvil's "against FCP" job, from Anvil's own client.
  - Check whether the Rust `age` crate (0.11 or later) supports the hybrid recipient; Chrome and Firefox's DTLS in WebRTC; aws-lc-rs on Android, iOS and Windows for Anvil's builds; and whether rustls verifies ML-DSA.
  - The crypto catalog, and its test.
- **Q1 — FCP's TLS hybrid everywhere.**
  - One provider (`fcp_crypto::tls::install_provider`), `ring` removed from rustls features, forge-rtmp on aws-lc-rs (a forge-media release).
  - `tls.key_exchange`, with internal connections at `hybrid_required`.
  - The proxy on OpenSSL 3.5 or later with `ssl_ecdh_curve`, and the D8 and site compose files with it.
  - Proved by the Q0 nightly check, and by a test that a classical-only client is refused on an internal listener and accepted on a public one.
- **Q2 — Anvil hybrid.**
  - `anvil-core` on aws-lc-rs, on every platform it builds for.
  - Anvil's HTTPS to FCP through the same rustls client.
  - Proved by Anvil's against-FCP probe and a call whose SIP over TLS is hybrid.
  - An Anvil release, after you agree to it.
- **Q3 — The recovery key and wrapped keys.**
  - The hybrid recovery recipient, old recipients still read, `--check-kek` warning about a classical copy, `docs/KEY_MANAGEMENT_GUIDE.md` and the restore test updated.
  - `scripts/secrets-to-manager.sh` and `fcp-admin --recover` taught the new recipient.
- **Q4 — Media key reporting and policy.**
  - How each leg's keys travelled, on CDRs, call quality and metrics.
  - `media.srtp_requires_pq`.
  - The admin UI showing it on a call's details.
- **Q5 — Signatures, when verifiers exist.**
  - The internal CAs on ML-DSA-65, behind a setting, with mixed chains during a rolling upgrade.
  - Started only when Q0's check finds rustls verifying ML-DSA, and decided again then.

Q1 and Q2 remove the "decrypt later" exposure of every phone app call and every admin session. Q3 removes it from backups. Q4 shows what is left and lets a tenant refuse it. Q5 is the long tail, which we don't control.

## 5. What this does not fix

- **WebRTC media keys** stay classical until DTLS 1.3 with hybrid groups exists in forge-rtp's OpenSSL and in browsers. The browser-to-gateway hop is the one exposed; the gateway's side to the room is SDES over hybrid TLS after Q1. This is measured in Q0 and reported per leg in Q4.
- **Carriers' trunks** use whatever key exchange the carrier's TLS offers. FCP offers the hybrid, and Q4 reports what was agreed.
- **Desk phones** use their firmware's TLS. Most offer classical groups only, and that is reported per leg.
- **WebPKI, STIR/SHAKEN, SAML and OIDC, APNs and FCM** signatures change when their ecosystems do.
- **SIP digest's MD5** is a classical weakness, not a quantum one. It is outside this plan.

## 6. Questions

All nine were agreed on 2026-12-30, each on its recommendation.


1. **Internal connections required to be hybrid (§3.2)?** Recommended: yes. Both ends are ours after Q1, and a classical internal handshake then means a misbuilt node.
2. **A default for `tls.key_exchange` on public listeners?** Recommended: `hybrid_preferred`. Requiring it would refuse every desk phone, carrier and older browser today.
3. **`media.srtp_requires_pq` off by default (§3.4)?** Recommended: yes, and on for D8, to find what breaks.
4. **The recovery key's hybrid format (§3.5):** age's own post-quantum recipient if the Rust crate has it, else FCP's own stanza?
   - Recommended: age's format, so `age` and `rage` can open a recovery copy outside FCP.
   - If the crate lacks it, use FCP's own stanza until it has it, and accept that recovery then needs `fcp-admin --recover`.
5. **Re-wrap existing recovery copies at upgrade, or on the next KEK rotation?** Recommended: at upgrade, once, logged. Old backups still hold the classical copy, which is unavoidable and stated in the release notes.
   - A hybrid recipient is a new key pair; it cannot be made from the operator's X25519 one. So "at upgrade" means on the first start after the operator sets a hybrid `FCP_RECOVERY_RECIPIENT`. Until then `--check-kek` and the beacon's `kek` check warn that the recovery copy is classical, and the upgrade notes tell the operator how to make the new key.
6. **Anvil on aws-lc-rs everywhere, or ring where aws-lc-rs won't build?** Recommended: aws-lc-rs everywhere. If one platform can't build it, Q2 stops and asks rather than shipping a mixed client.
7. **Which ML-KEM level?** Recommended: ML-KEM-768 (X25519MLKEM768), the only hybrid group with wide support. ML-KEM-1024 (CNSA 2.0's choice) is reconsidered when rustls and OpenSSL offer `SecP384r1MLKEM1024` by default.
8. **AES-256 SRTP preferred where both sides offer it?** Recommended: yes for FCP's own legs (trunks, rooms, Anvil). For phones, keep their order. AES-128 is not broken by Grover in practice, but AES-256 costs little.
9. **Should the D8 nginx change go out before Q1, as a small PR of its own?** Recommended: yes. It is a one-image change that covers sign-in and the API at once.
