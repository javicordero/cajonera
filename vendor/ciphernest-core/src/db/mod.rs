pub mod metadata;
pub mod migration;
pub mod schema;

pub use metadata::{
    compute_fingerprint, Database, EncryptedFileRecord, KeyMetadata, OperationRecord,
};
pub use migration::{
    acquire_migration_lock, available_disk_bytes, build_shadow_database, classify_recovery,
    classify_scheme, cleanup_legacy_backup, create_journal, execute_database_switch,
    inspect_artifacts, inspect_db_scheme, migrate_vault, migrate_vault_with_hook, observe_artifact,
    read_journal, required_disk_bytes, resume_migration, rollback_migration, rollback_vault,
    update_journal, validate_transition, ArtifactKind, ArtifactObservation, CleanupOutcome,
    DatabaseSchemeObservation, EnvelopeObservation, FaultPoint, JournalObservation, MigrateError,
    MigrateResult, MigrationError, MigrationJournal, MigrationLock, MigrationOutcome,
    MigrationPaths, MigrationState, RecoveryAction, RecoveryClassification, RollbackReport,
    SchemeClassification, SchemeInspection, ShadowBuildReport, ShadowBuildRequest, SwitchReport,
    SwitchRequest, TableVerification, TransitionKind, VerificationReport,
};
