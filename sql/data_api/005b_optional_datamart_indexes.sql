-- OPTIONAL — touches Otto1890_DataMart (DDL). Not run by apply_all.ps1.
-- Only if DBA approves supporting indexes on ~47M FactHoldings.
USE [Otto1890_DataMart];
GO

IF NOT EXISTS (
    SELECT 1 FROM sys.indexes
    WHERE object_id = OBJECT_ID(N'dbo.FactHoldings') AND name = N'IX_FactHoldings_UniqueNumber_DateKey'
)
BEGIN
    CREATE NONCLUSTERED INDEX IX_FactHoldings_UniqueNumber_DateKey
        ON dbo.FactHoldings (UniqueNumber, DateKey)
        INCLUDE (ClientKey, SecurityKey, SourceKey, Quantity, UnitPrice, MarketValue, MarketValueZAR, BookCost, ExchangeRateZAR, Isdeleted, ISIN, SourceName)
        WITH (ONLINE = ON, MAXDOP = 4);
END
GO

IF NOT EXISTS (
    SELECT 1 FROM sys.indexes
    WHERE object_id = OBJECT_ID(N'dbo.FactHoldings') AND name = N'IX_FactHoldings_SecurityKey_DateKey'
)
BEGIN
    CREATE NONCLUSTERED INDEX IX_FactHoldings_SecurityKey_DateKey
        ON dbo.FactHoldings (SecurityKey, DateKey)
        INCLUDE (UniqueNumber, SourceKey, ClientKey, Isdeleted, ISIN)
        WITH (ONLINE = ON, MAXDOP = 4);
END
GO

IF NOT EXISTS (
    SELECT 1 FROM sys.indexes
    WHERE object_id = OBJECT_ID(N'dbo.DimClient') AND name = N'IX_DimClient_BranchCode_IsCurrent'
)
BEGIN
    CREATE NONCLUSTERED INDEX IX_DimClient_BranchCode_IsCurrent
        ON dbo.DimClient (BranchCode, IsCurrent)
        INCLUDE (UniqueNumber, Fullname, ClientType, ClientKey);
END
GO

PRINT N'005b optional DataMart indexes applied (or already present).';
GO
