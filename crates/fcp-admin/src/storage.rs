//! Storage backend initialization for fcp-admin.

use anyhow::{Context, Result};
use fcp_core::DynStorage;
use fcp_storage_postgres::{PostgresConfig, PostgresStorage};
use std::sync::Arc;
use std::time::Duration;
use tracing::info;

use crate::config::StorageConfig;

/// Storage initialization result.
pub struct StorageResult {
    pub dyn_storage: Arc<DynStorage>,
    pub flow_store: Arc<dyn fcp_flow::storage::FlowStore>,
    /// The store itself, for what only the admin keeps (the services
    /// record, `docs/SERVICES.md`).
    pub postgres: Arc<PostgresStorage>,
}

/// Initialize PostgreSQL storage backend from configuration.
pub async fn initialize_storage(config: &StorageConfig) -> Result<StorageResult> {
    let pg_config = PostgresConfig {
        connection_string: config.database_url.clone(),
        read_replica_url: config.read_replica_url.clone(),
        max_replica_lag: Duration::from_secs(config.max_replica_lag_secs),
        max_connections: config.max_connections,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    };

    let storage = PostgresStorage::new(pg_config)
        .await
        .context("Failed to initialize PostgreSQL storage")?;

    let storage = Arc::new(storage);

    // Create SIP trace store backed by the same PostgreSQL pool
    let sip_trace_store = Arc::new(fcp_storage_postgres::sip_trace::PostgresSipTraceStore::new(
        storage.pool().clone(),
    ));

    // Create API token store backed by the same PostgreSQL pool
    let api_token_store = Arc::new(fcp_storage_postgres::api_token::PostgresApiTokenStore::new(
        storage.pool().clone(),
    ));

    // Create prompt store backed by the same PostgreSQL pool
    let prompt_store = Arc::new(fcp_storage_postgres::prompt::PostgresPromptStore::new(
        storage.pool().clone(),
    ));

    // Create flow trace store backed by the same PostgreSQL pool
    let flow_trace_store = Arc::new(
        fcp_storage_postgres::flow_trace::PostgresFlowTraceStore::new(storage.pool().clone()),
    );

    let emergency_store = Arc::new(
        fcp_storage_postgres::emergency::PostgresEmergencyStore::new(storage.pool().clone()),
    );
    let compliance_store = Arc::new(
        fcp_storage_postgres::compliance::PostgresComplianceStore::new(storage.pool().clone()),
    );
    let recording_store = Arc::new(
        fcp_storage_postgres::recording::PostgresRecordingStore::new(storage.pool().clone()),
    );
    let dyn_st = DynStorage::from_all_in_one(storage.clone())
        .with_emergency_store(emergency_store as Arc<dyn fcp_core::e911::EmergencyStore>)
        .with_compliance_store(compliance_store as Arc<dyn fcp_core::compliance::ComplianceStore>)
        .with_sitting_store(Arc::new(
            fcp_storage_postgres::sittings::PostgresSittingStore::new(storage.pool().clone()),
        ))
        .with_registrant_store(Arc::new(
            fcp_storage_postgres::sittings::PostgresRegistrantStore::new(storage.pool().clone()),
        ))
        .with_rtmp_destination_store(
            storage.clone() as Arc<dyn fcp_core::webinar::RtmpDestinationStore>
        )
        .with_question_store(Arc::new(
            fcp_storage_postgres::questions::PostgresQuestionStore::new(storage.pool().clone()),
        ))
        .with_chat_store(Arc::new(
            fcp_storage_postgres::chat::PostgresChatStore::new(storage.pool().clone()),
        ))
        .with_recording_store(
            recording_store.clone() as Arc<dyn fcp_core::recording::RecordingStore>
        )
        .with_call_recording_store(
            recording_store as Arc<dyn fcp_core::recording::CallRecordingStore>,
        )
        .with_encryption_store(storage.clone() as Arc<dyn fcp_core::encryption::EncryptionStore>)
        .with_sip_trace_store(sip_trace_store as Arc<dyn fcp_core::sip_trace::SipTraceStore>)
        .with_api_token_store(api_token_store as Arc<dyn fcp_core::storage::ApiTokenStore>)
        .with_totp_store(storage.clone() as Arc<dyn fcp_core::totp::TotpStore>)
        .with_identity_store(storage.clone() as Arc<dyn fcp_core::identity::IdentityStore>)
        .with_login_session_store(Arc::new(
            fcp_storage_postgres::login_session::PostgresLoginSessionStore::new(
                storage.pool().clone(),
            ),
        ) as Arc<dyn fcp_core::session::LoginSessionStore>)
        .with_prompt_store(prompt_store as Arc<dyn fcp_core::prompt::PromptStore>)
        .with_flow_trace_store(flow_trace_store as Arc<dyn fcp_core::flow_trace::FlowTraceStore>)
        .with_config_template_store(
            storage.clone() as Arc<dyn fcp_core::storage::ConfigTemplateStore>
        )
        .with_subject_data_store(
            storage.clone() as Arc<dyn fcp_core::subject_request::SubjectDataStore>
        )
        .with_subject_erase_store(
            storage.clone() as Arc<dyn fcp_core::subject_erasure::SubjectEraseStore>
        )
        .with_offboarding_store(storage.clone() as Arc<dyn fcp_core::offboarding::OffboardingStore>)
        .with_group_store(storage.clone() as Arc<dyn fcp_core::group::GroupStore>)
        .with_brand_store(storage.clone() as Arc<dyn fcp_core::branding::BrandStore>)
        .with_speech_store(storage.clone() as Arc<dyn fcp_core::speech::SpeechSettingsStore>)
        .with_speech_account_store(storage.clone() as Arc<dyn fcp_core::speech::SpeechAccountStore>)
        .with_speech_usage_store(storage.clone() as Arc<dyn fcp_core::speech::SpeechUsageStore>)
        .with_backup_store(storage.clone() as Arc<dyn fcp_core::backup::BackupStore>)
        .with_dial_plan_store(storage.clone() as Arc<dyn fcp_core::dial_plan::DialPlanStore>)
        .with_storage_usage_store(
            storage.clone() as Arc<dyn fcp_core::storage_usage::StorageUsageStore>
        )
        .with_sign_in_security_store(
            storage.clone() as Arc<dyn fcp_core::sign_in_security::SignInSecurityStore>
        )
        .with_email_relay_store(storage.clone() as Arc<dyn fcp_core::email_relay::EmailRelayStore>)
        .with_snmp_store(storage.clone() as Arc<dyn fcp_core::snmp::SnmpStore>)
        .with_settings_store(storage.clone() as Arc<dyn fcp_core::settings::SettingsStore>)
        .with_pstn_account_store(storage.clone() as Arc<dyn fcp_core::pstn::PstnAccountStore>)
        .with_email_delivery_store(
            storage.clone() as Arc<dyn fcp_core::email_delivery::EmailDeliveryStore>
        )
        .with_contact_store(storage.clone() as Arc<dyn fcp_core::contact::ContactStore>)
        .with_parking_lot_store(storage.clone() as Arc<dyn fcp_core::parking::ParkingLotStore>)
        .with_phone_model_store(storage.clone() as Arc<dyn fcp_core::phone_model::PhoneModelStore>)
        .with_pbx_group_store(storage.clone() as Arc<dyn fcp_core::pbx_groups::PbxGroupStore>)
        .with_account_code_store(
            storage.clone() as Arc<dyn fcp_core::account_codes::AccountCodeStore>
        )
        .with_line_label_store(storage.clone() as Arc<dyn fcp_core::line_label::LineLabelStore>)
        .with_call_quality_store(
            storage.clone() as Arc<dyn fcp_core::call_quality::CallQualityStore>
        )
        .with_device_capture_store(
            storage.clone() as Arc<dyn fcp_core::device_capture::DeviceCaptureStore>
        )
        .with_presence_status_store(
            storage.clone() as Arc<dyn fcp_core::presence_status::PresenceStatusStore>
        )
        .with_provisioning_store(
            storage.clone() as Arc<dyn fcp_core::provisioning::ProvisioningStore>
        );

    info!("PostgreSQL storage initialized successfully (with SIP trace, API token, prompt, flow trace, and config template stores)");
    Ok(StorageResult {
        dyn_storage: Arc::new(dyn_st),
        flow_store: storage.clone() as Arc<dyn fcp_flow::storage::FlowStore>,
        postgres: storage.clone(),
    })
}
