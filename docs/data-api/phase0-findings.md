# Otto1890 Data Api — Phase 0 findings

**Date:** 2026-12-01  
**Server:** `JNBUT-SQL04\I01`  
**AI / app DB:** **Otto1890_DataApi** (views/procs/audit — isolated)
**Holdings DB:** **Otto1890_DataMart** (confirmed — `FactHoldings`, `DimClient`, `DimSecurity`, …; read-only refs)
**Branch ACL:** `DM_Wealth.dbo.EmployeeLookup` (cross-db; read-only)

## Go / no-go

| Gate | Call | Notes |
|---|---|---|
| Star schema present | **Go** | Tables exist under `Otto1890_DataMart.dbo` |
| Safe `ai` views still required | **Yes** | Tables hold PII (IdentityNumber, CRMNumber, SourceAccountNumber, …); `ai_executor` must not get table SELECT |
| DimClient SCD2 | **Confirmed pattern** | `ClientKey`, `IsCurrent`, `EffectiveStartDate`/`EndDate` — join holdings by fact `ClientKey` |
| Security ticker | **Go** | `DimSecurity.SecurityCode` (aliased as Ticker in `ai.vw_Security`) |
| SecurityTypeGroup | **Go** | On `DimSecurityType`, not DimSecurity |
| ShareType on DataMart | **Gap** | No ShareType column on Fact/DimSecurity; `Share Scheme` is on EmployeeLookup only. Share-type filters return null until modelled |
| Money columns | **Go** | `Quantity`, `UnitPrice`, `MarketValue`, `BookCost`, `ExchangeRateZAR`, `MarketValueZAR` (decimal) |
| Branch on client | **Go** | `DimClient.BranchCode` |
| EmployeeLookup | **Go** | Columns include `BR`, `E-mail address for e-mailer`, `Partner`, `Share Scheme` |

## Column mapping used by `ai` views

| AI field | Source |
|---|---|
| Ticker | `DimSecurity.SecurityCode` |
| Price | `FactHoldings.UnitPrice` |
| FxRate | `FactHoldings.ExchangeRateZAR` |
| SourceCode (display) | `FactHoldings.SourceName` |
| SourceKey (join latest) | `FactHoldings.SourceKey` |
| SecurityTypeGroup | `DimSecurityType.SecurityTypeGroup` |
| Never expose | IdentityNumber_RegistrationNumber, Passport*, CRMNumber, CounterpartID, SourceAccountNumber, Email/Mobile/Address, DocumentPassword, SARSTaxNumber |

## Active client (proposed)

Has a row in `ai.LatestValuation` (latest non-deleted FactHoldings per UniqueNumber+SourceKey).

## Live volume / quality (2026-12-01)

- `FactHoldings` ≈ **47.1M** rows
- SCD2: **30,296** `UniqueNumber` values with multiple `ClientKey`s — holdings must join on fact `ClientKey`, never `IsCurrent` alone
- Duplicate sample at grain `UniqueNumber×DateKey×SecurityKey×SourceKey×SourceAccountNumber` exists (e.g. counts 2–5); index/ETL review recommended before heavy aggregates

## Follow-ups

- [x] Confirm star schema on Otto1890_DataMart + column inventory
- [x] Isolate AI objects in **Otto1890_DataApi** (cross-db refs only)
- [ ] DBA apply `000–005` (current login lacks `CREATE DATABASE`)
- [ ] Run `ai.RefreshLatestValuation` after apply
- [x] ShareType decision: **deferred** — no column on DataMart; EmployeeLookup `Share Scheme` blank/advisor-level; use `securityTypeGroup` (Phase 6)
- [x] POPIA response allowlist code (`popia.rs`) — formal sign-off still pending
- [x] OAuth protected-resource metadata endpoint — connector runbook still pending
