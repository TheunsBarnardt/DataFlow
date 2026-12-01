-- Otto1890 Data Api — 005 indexes on Otto1890_DataApi only
-- Does not create indexes on Otto1890_DataMart / DM_Wealth.
-- Optional DataMart perf indexes: 005b_optional_datamart_indexes.sql (skipped by default).
USE [Otto1890_DataApi];
GO

IF NOT EXISTS (
    SELECT 1 FROM sys.indexes
    WHERE object_id = OBJECT_ID(N'ai.LatestValuation') AND name = N'IX_LatestValuation_AsOfDate'
)
BEGIN
    CREATE NONCLUSTERED INDEX IX_LatestValuation_AsOfDate
        ON ai.LatestValuation (AsOfDate)
        INCLUDE (UniqueNumber, SourceKey);
END
GO

IF NOT EXISTS (
    SELECT 1 FROM sys.indexes
    WHERE object_id = OBJECT_ID(N'ai.ClientRef') AND name = N'IX_ClientRef_CreatedAt'
)
BEGIN
    -- UniqueNumber already UNIQUE; CreatedAt for ops queries
    CREATE NONCLUSTERED INDEX IX_ClientRef_CreatedAt
        ON ai.ClientRef (CreatedAt)
        INCLUDE (UniqueNumber, ClientRef);
END
GO

PRINT N'005 indexes applied on Otto1890_DataApi (or already present).';
GO
