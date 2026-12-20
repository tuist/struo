use sea_orm_migration::prelude::*;

pub struct M20261220000000CreateEvidenceFindings;

impl MigrationName for M20261220000000CreateEvidenceFindings {
    fn name(&self) -> &'static str {
        "m20261220_000000_create_evidence_findings"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M20261220000000CreateEvidenceFindings {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(EvidenceFindings::Table)
                    .if_not_exists()
                    .col(text(EvidenceFindings::Id).primary_key())
                    .col(text(EvidenceFindings::RecordType))
                    .col(ColumnDef::new(EvidenceFindings::Subject).text())
                    .col(text(EvidenceFindings::Status))
                    .col(text(EvidenceFindings::ConcludedByKind))
                    .col(text(EvidenceFindings::ConcludedByIdentity))
                    .col(text(EvidenceFindings::RecordedBy))
                    .col(text(EvidenceFindings::Revision))
                    .col(text(EvidenceFindings::ContentDigest))
                    .col(ColumnDef::new(EvidenceFindings::ImportedFrom).text())
                    .col(text(EvidenceFindings::BodyJson))
                    .col(
                        ColumnDef::new(EvidenceFindings::CreatedAtUnixMs)
                            .big_integer()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;
        for (name, columns) in [
            (
                "idx_evidence_findings_type_created",
                vec![
                    EvidenceFindings::RecordType,
                    EvidenceFindings::CreatedAtUnixMs,
                ],
            ),
            (
                "idx_evidence_findings_subject_created",
                vec![EvidenceFindings::Subject, EvidenceFindings::CreatedAtUnixMs],
            ),
            (
                "idx_evidence_findings_content_digest",
                vec![EvidenceFindings::ContentDigest],
            ),
        ] {
            let mut index = Index::create();
            index
                .name(name)
                .table(EvidenceFindings::Table)
                .if_not_exists();
            for column in columns {
                index.col(column);
            }
            manager.create_index(index.clone()).await?;
        }
        manager
            .create_table(
                Table::create()
                    .table(EvidenceExclusionChecks::Table)
                    .if_not_exists()
                    .col(text(EvidenceExclusionChecks::Subject))
                    .col(text(EvidenceExclusionChecks::Covered))
                    .col(
                        ColumnDef::new(EvidenceExclusionChecks::CheckedAtUnixMs)
                            .big_integer()
                            .not_null(),
                    )
                    .primary_key(
                        Index::create()
                            .col(EvidenceExclusionChecks::Subject)
                            .col(EvidenceExclusionChecks::Covered),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(EvidenceExclusionChecks::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(EvidenceFindings::Table).to_owned())
            .await
    }
}

fn text(column: impl IntoIden) -> ColumnDef {
    ColumnDef::new(column).text().not_null().to_owned()
}

#[derive(DeriveIden)]
enum EvidenceFindings {
    Table,
    Id,
    RecordType,
    Subject,
    Status,
    ConcludedByKind,
    ConcludedByIdentity,
    RecordedBy,
    Revision,
    ContentDigest,
    ImportedFrom,
    BodyJson,
    CreatedAtUnixMs,
}

#[derive(DeriveIden)]
enum EvidenceExclusionChecks {
    Table,
    Subject,
    Covered,
    CheckedAtUnixMs,
}
