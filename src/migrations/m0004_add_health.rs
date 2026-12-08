//! How each credential is doing for each slot it serves: the recent uses the
//! health check reads, and where it last stood.

use laterite_core::strata::*;

use crate::schema::{VaultHealth as Health, VaultItems as Items};

pub struct Migration;

#[async_trait(?Send)]
impl laterite_core::Migration for Migration {
    fn name(&self) -> &str {
        "0004_add_health"
    }

    async fn up(&self, s: &mut Schema<'_>) -> CoreResult<()> {
        s.exec(
            Table::create()
                .table(Health::Table)
                .col(
                    ColumnDef::new(Health::Id)
                        .big_integer()
                        .not_null()
                        .auto_increment()
                        .primary_key(),
                )
                .col(ColumnDef::new(Health::ItemId).big_integer().not_null())
                .col(key_col(Health::Slot).not_null())
                .col(
                    ColumnDef::new(Health::Streak)
                        .big_integer()
                        .not_null()
                        .default(0),
                )
                .col(key_col(Health::Recent).not_null())
                .col(ColumnDef::new(Health::LastSuccessAt).text())
                .col(ColumnDef::new(Health::LastFailureAt).text())
                .col(key_col(Health::State).not_null())
                .col(ColumnDef::new(Health::StateSince).text().not_null())
                .col(ColumnDef::new(Health::Reason).text())
                .foreign_key(
                    ForeignKey::create()
                        .from(Health::Table, Health::ItemId)
                        .to(Items::Table, Items::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        s.exec(
            Index::create()
                .name("idx_vault_health_item_slot")
                .table(Health::Table)
                .col(Health::ItemId)
                .col(Health::Slot)
                .unique()
                .to_owned(),
        )
        .await
    }

    async fn down(&self, s: &mut Schema<'_>) -> CoreResult<()> {
        s.exec(Table::drop().table(Health::Table).to_owned()).await
    }
}
