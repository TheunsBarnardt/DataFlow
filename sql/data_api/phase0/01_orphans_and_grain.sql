-- Otto1890 Data Api — Phase 0 (READ ONLY)
-- Target: JNBUT-SQL04\I01 / Otto1890_DataMart
USE [Otto1890_DataMart];
GO

SELECT TABLE_NAME
FROM INFORMATION_SCHEMA.TABLES
WHERE TABLE_SCHEMA = N'dbo'
  AND TABLE_NAME IN (
    N'FactHoldings', N'DimClient', N'DimSecurity', N'DimSecurityType',
    N'DimCurrency', N'DimDate', N'DimHoliday', N'DimSource'
  )
ORDER BY TABLE_NAME;
GO

-- Grain candidate: DateKey x ClientKey x SecurityKey x SourceKey x SourceAccountNumber
SELECT TOP (20)
    UniqueNumber, DateKey, SecurityKey, SourceKey, SourceAccountNumber, COUNT(*) AS DupCnt
FROM dbo.FactHoldings WITH (NOLOCK)
WHERE ISNULL(Isdeleted, 0) = 0
GROUP BY UniqueNumber, DateKey, SecurityKey, SourceKey, SourceAccountNumber
HAVING COUNT(*) > 1
ORDER BY DupCnt DESC;
GO

-- DimClient SCD2
SELECT TOP (20) UniqueNumber, COUNT(DISTINCT ClientKey) AS ClientKeyCount
FROM dbo.DimClient WITH (NOLOCK)
GROUP BY UniqueNumber
HAVING COUNT(DISTINCT ClientKey) > 1
ORDER BY ClientKeyCount DESC;
GO

SELECT
    (SELECT COUNT_BIG(*) FROM dbo.FactHoldings WITH (NOLOCK)) AS FactHoldingsRows,
    (SELECT COUNT_BIG(*) FROM dbo.DimClient WITH (NOLOCK)) AS DimClientRows,
    (SELECT COUNT_BIG(*) FROM dbo.DimSecurity WITH (NOLOCK)) AS DimSecurityRows;
GO
