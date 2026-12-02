-- Otto1890 Data Api — 003 safe views in Otto1890_DataApi
-- Three-part names into Otto1890_DataMart — no objects created on DataMart.
-- Never expose: IdentityNumber_RegistrationNumber, SourceAccountNumber, CounterpartID, CRMNumber,
-- Passport*, EmailAddress, MobileNumber, addresses, DocumentPassword, SARSTaxNumber, etc.
USE [Otto1890_DataApi];
GO

IF TYPE_ID(N'ai.BranchList') IS NULL
BEGIN
    CREATE TYPE ai.BranchList AS TABLE (
        BranchCode VARCHAR(50) NOT NULL PRIMARY KEY
    );
END
GO

IF OBJECT_ID(N'ai.vw_Client', N'V') IS NOT NULL DROP VIEW ai.vw_Client;
GO
CREATE VIEW ai.vw_Client
AS
SELECT
    c.ClientKey,
    c.UniqueNumber,
    c.ClientType,
    COALESCE(
        NULLIF(LTRIM(RTRIM(c.Fullname)), N''),
        NULLIF(LTRIM(RTRIM(CONCAT(ISNULL(c.Firstname, N''), N' ', ISNULL(c.Lastname, N'')))), N'')
    ) AS Fullname,
    c.InvestmentStrategy,
    c.MandateType,
    c.BranchCode,
    c.PartnerCode,
    c.Status,
    c.IsCurrent
FROM [Otto1890_DataMart].dbo.DimClient AS c WITH (NOLOCK);
GO

IF OBJECT_ID(N'ai.vw_Security', N'V') IS NOT NULL DROP VIEW ai.vw_Security;
GO
CREATE VIEW ai.vw_Security
AS
SELECT
    s.SecurityKey,
    s.ISIN,
    s.SecurityCode AS Ticker,
    s.SecurityName,
    st.SecurityTypeGroup,
    st.SecurityTypeCode,
    st.SecurityTypeName,
    cur.SecurityCurrency AS CurrencyCode,
    CAST(NULL AS VARCHAR(50)) AS ShareType  -- not on DimSecurity; reserved for future / EmployeeLookup Share Scheme joins
FROM [Otto1890_DataMart].dbo.DimSecurity AS s WITH (NOLOCK)
LEFT JOIN [Otto1890_DataMart].dbo.DimSecurityType AS st WITH (NOLOCK)
    ON st.SecurityTypeKey = s.SecurityTypeKey
LEFT JOIN [Otto1890_DataMart].dbo.DimCurrency AS cur WITH (NOLOCK)
    ON cur.CurrencyKey = s.CurrencyKey;
GO

IF OBJECT_ID(N'ai.vw_Holding', N'V') IS NOT NULL DROP VIEW ai.vw_Holding;
GO
CREATE VIEW ai.vw_Holding
AS
SELECT
    f.HoldingKey,
    f.DateKey,
    f.ClientKey,
    f.UniqueNumber,
    f.SecurityKey,
    f.SourceKey,
    f.Date AS AsOfDate,
    f.Quantity,
    f.UnitPrice AS Price,
    f.MarketValue,
    f.MarketValueZAR,
    f.BookCost,
    f.ExchangeRateZAR AS FxRate,
    f.SecurityCurrency AS CurrencyCode,
    f.SourceName AS SourceCode,
    f.ISIN,
    s.SecurityCode AS Ticker,
    s.SecurityName,
    st.SecurityTypeGroup,
    CAST(NULL AS VARCHAR(50)) AS ShareType,
    c.BranchCode,
    COALESCE(
        NULLIF(LTRIM(RTRIM(c.Fullname)), N''),
        NULLIF(LTRIM(RTRIM(CONCAT(ISNULL(c.Firstname, N''), N' ', ISNULL(c.Lastname, N'')))), N'')
    ) AS ClientFullname,
    c.ClientType,
    c.IsCurrent AS ClientIsCurrent
FROM [Otto1890_DataMart].dbo.FactHoldings AS f WITH (NOLOCK)
INNER JOIN [Otto1890_DataMart].dbo.DimClient AS c WITH (NOLOCK)
    ON c.ClientKey = f.ClientKey
LEFT JOIN [Otto1890_DataMart].dbo.DimSecurity AS s WITH (NOLOCK)
    ON s.SecurityKey = f.SecurityKey
LEFT JOIN [Otto1890_DataMart].dbo.DimSecurityType AS st WITH (NOLOCK)
    ON st.SecurityTypeKey = f.SecurityTypeKey
WHERE ISNULL(f.Isdeleted, 0) = 0;
GO

IF OBJECT_ID(N'security.fn_AiUserClientPredicate', N'IF') IS NOT NULL
    DROP FUNCTION security.fn_AiUserClientPredicate;
GO
CREATE FUNCTION security.fn_AiUserClientPredicate(@UniqueNumber VARCHAR(50))
RETURNS TABLE
AS
RETURN
(
    SELECT 1 AS AccessResult
    WHERE CONVERT(NVARCHAR(128), SESSION_CONTEXT(N'UserId')) IS NOT NULL
      AND EXISTS (
            SELECT 1
            FROM security.UserClientAccess AS a
            WHERE a.UserId = TRY_CONVERT(UNIQUEIDENTIFIER, CONVERT(NVARCHAR(128), SESSION_CONTEXT(N'UserId')))
              AND a.UniqueNumber = @UniqueNumber
              AND a.ValidFrom <= CAST(SYSUTCDATETIME() AS DATE)
              AND (a.ValidTo IS NULL OR a.ValidTo >= CAST(SYSUTCDATETIME() AS DATE))
      )
);
GO

-- Refresh helper for latest snapshot (reads FactHoldings via three-part name; writes local table)
IF OBJECT_ID(N'ai.RefreshLatestValuation', N'P') IS NOT NULL
    DROP PROCEDURE ai.RefreshLatestValuation;
GO
CREATE PROCEDURE ai.RefreshLatestValuation
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    TRUNCATE TABLE ai.LatestValuation;
    INSERT INTO ai.LatestValuation (UniqueNumber, SourceKey, DateKey, AsOfDate)
    SELECT
        f.UniqueNumber,
        f.SourceKey,
        f.DateKey,
        f.Date
    FROM (
        SELECT
            UniqueNumber,
            SourceKey,
            DateKey,
            Date,
            ROW_NUMBER() OVER (PARTITION BY UniqueNumber, SourceKey ORDER BY DateKey DESC, HoldingKey DESC) AS rn
        FROM [Otto1890_DataMart].dbo.FactHoldings WITH (NOLOCK)
        WHERE ISNULL(Isdeleted, 0) = 0
    ) f
    WHERE f.rn = 1;
END
GO
