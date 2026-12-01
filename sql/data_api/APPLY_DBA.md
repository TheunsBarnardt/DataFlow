# DBA apply — Otto1890 Data Api

**Server:** `JNBUT-SQL04\I01`  
**New database (all ai/security objects):** `Otto1890_DataApi`  
**Read-only references (unchanged):** `Otto1890_DataMart` (star schema), `DM_Wealth` (EmployeeLookup)

No schemas, tables, views, or indexes are created on DataMart or DM_Wealth by the default pack.

## Order

```powershell
sqlcmd -S "JNBUT-SQL04\I01" -E -C -i 000_create_database.sql
sqlcmd -S "JNBUT-SQL04\I01" -E -C -i 001_schema.sql
sqlcmd -S "JNBUT-SQL04\I01" -E -C -i 002_permissions.sql   # set real ai_executor password first
sqlcmd -S "JNBUT-SQL04\I01" -E -C -i 003_views_rls.sql
sqlcmd -S "JNBUT-SQL04\I01" -E -C -i 004_procedures.sql
sqlcmd -S "JNBUT-SQL04\I01" -E -C -i 005_indexes.sql
sqlcmd -S "JNBUT-SQL04\I01" -E -d Otto1890_DataApi -C -Q "EXEC ai.RefreshLatestValuation;"
```

Or: `.\apply_all.ps1` from this folder.

## Isolation notes

- Views use three-part names (`[Otto1890_DataMart].dbo.*`, `[DM_Wealth].dbo.EmployeeLookup`).
- `ai_executor` connects only to **Otto1890_DataApi** with `EXECUTE` on schema `ai`.
- Procs use `EXECUTE AS OWNER`; `TRUSTWORTHY ON` for that DB so OWNER can read source DBs.
- Database owner must already have SELECT on DataMart dims/facts and `DM_Wealth.dbo.EmployeeLookup`.
- If `EXEC ai.ListBranchesForEmail` fails with **Msg 916** (`DM_Wealth` under current security context) while `SELECT` on `security.vw_PrincipalBranches` works, `TRUSTWORTHY` is off or owner lacks cross-db rights — re-run `002_permissions.sql` or: `ALTER DATABASE [Otto1890_DataApi] SET TRUSTWORTHY ON;`.

## Optional (affects source DBs — not in apply_all)

| Script | Effect |
|---|---|
| `002b_optional_source_grants.sql` | SELECT grants for `ai_executor` on DataMart/DM_Wealth |
| `005b_optional_datamart_indexes.sql` | Supporting indexes on FactHoldings / DimClient |

## Post-apply checks

```sql
USE Otto1890_DataApi;
SELECT SCHEMA_NAME(schema_id), name FROM sys.objects WHERE schema_id IN (SCHEMA_ID('ai'), SCHEMA_ID('security'));
EXEC ai.ListBranchesForEmail @Email = N'someone@sasfin.com';
SELECT COUNT(*) FROM ai.LatestValuation;
```
