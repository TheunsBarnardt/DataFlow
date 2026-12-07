-- Otto1890 Data Api — 004 procedures (Otto1890_DataApi)
-- Server injects @Branches; empty = zero rows. Never trust client-widened branch lists.
-- EXECUTE AS OWNER: ai_executor cannot SELECT views directly (branch ACL in procs only).
USE [Otto1890_DataApi];
GO

-- TVP permission for table-valued params
IF TYPE_ID(N'ai.BranchList') IS NOT NULL
    GRANT EXECUTE ON TYPE::[ai].[BranchList] TO [ai_executor_role];
GO

CREATE OR ALTER PROCEDURE ai.EnsureClientRef
    @UniqueNumber VARCHAR(50),
    @ClientRef UNIQUEIDENTIFIER OUTPUT
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SELECT @ClientRef = ClientRef FROM ai.ClientRef WHERE UniqueNumber = @UniqueNumber;
    IF @ClientRef IS NULL
    BEGIN
        INSERT INTO ai.ClientRef (UniqueNumber) VALUES (@UniqueNumber);
        SELECT @ClientRef = ClientRef FROM ai.ClientRef WHERE UniqueNumber = @UniqueNumber;
    END
END
GO

CREATE OR ALTER PROCEDURE ai.ListBranchesForEmail
    @Email NVARCHAR(320)
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SELECT DISTINCT BranchCode
    FROM security.vw_PrincipalBranches
    WHERE Email = @Email
       OR Partner = @Email
       OR Email LIKE N'%' + @Email + N'%'
       OR Partner LIKE N'%' + @Email + N'%'
    ORDER BY BranchCode;
END
GO

CREATE OR ALTER PROCEDURE ai.SearchClients
    @Branches ai.BranchList READONLY,
    @Query NVARCHAR(200),
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SET @Page = CASE WHEN @Page < 1 THEN 1 ELSE @Page END;
    SET @PageSize = CASE WHEN @PageSize < 1 THEN 50 WHEN @PageSize > 50 THEN 50 ELSE @PageSize END;
    DECLARE @Q NVARCHAR(200) = LTRIM(RTRIM(ISNULL(@Query, N'')));
    IF LEN(@Q) < 2 BEGIN RAISERROR(N'Search query minimum length is 2', 16, 1); RETURN; END
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;
    SET @Q = REPLACE(REPLACE(@Q, N'%', N'[%]'), N'_', N'[_]');

    INSERT INTO ai.ClientRef (UniqueNumber)
    SELECT DISTINCT c.UniqueNumber
    FROM ai.vw_Client c
    INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
    WHERE c.IsCurrent = 1
      AND (c.Fullname LIKE N'%' + @Q + N'%' OR c.UniqueNumber LIKE N'%' + @Q + N'%')
      AND NOT EXISTS (SELECT 1 FROM ai.ClientRef r WHERE r.UniqueNumber = c.UniqueNumber);

    SELECT
        r.ClientRef AS client_ref,
        c.Fullname AS fullname,
        c.ClientType AS client_type,
        c.BranchCode AS branch_code
    FROM ai.vw_Client c
    INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
    INNER JOIN ai.ClientRef r ON r.UniqueNumber = c.UniqueNumber
    WHERE c.IsCurrent = 1
      AND (c.Fullname LIKE N'%' + @Q + N'%' OR c.UniqueNumber LIKE N'%' + @Q + N'%')
    ORDER BY c.Fullname
    OFFSET (@Page - 1) * @PageSize ROWS FETCH NEXT @PageSize ROWS ONLY;
END
GO

CREATE OR ALTER PROCEDURE ai.ListClients
    @Branches ai.BranchList READONLY,
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SET @Page = CASE WHEN @Page < 1 THEN 1 ELSE @Page END;
    SET @PageSize = CASE WHEN @PageSize < 1 THEN 50 WHEN @PageSize > 50 THEN 50 ELSE @PageSize END;
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;

    -- Page first (stable order), then mint opaque client_refs only for the rows on this page.
    DECLARE @PageRows TABLE
    (
        UniqueNumber VARCHAR(50) NOT NULL PRIMARY KEY,
        Fullname NVARCHAR(MAX) NULL,
        ClientType NVARCHAR(200) NULL,
        BranchCode VARCHAR(50) NULL
    );

    INSERT INTO @PageRows (UniqueNumber, Fullname, ClientType, BranchCode)
    SELECT c.UniqueNumber, MAX(c.Fullname), MAX(c.ClientType), MAX(c.BranchCode)
    FROM ai.vw_Client c
    INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
    WHERE c.IsCurrent = 1
    GROUP BY c.UniqueNumber
    ORDER BY MAX(c.Fullname), c.UniqueNumber
    OFFSET (@Page - 1) * @PageSize ROWS FETCH NEXT @PageSize ROWS ONLY;

    INSERT INTO ai.ClientRef (UniqueNumber)
    SELECT p.UniqueNumber
    FROM @PageRows p
    WHERE NOT EXISTS (SELECT 1 FROM ai.ClientRef r WHERE r.UniqueNumber = p.UniqueNumber);

    SELECT
        r.ClientRef AS client_ref,
        p.Fullname AS fullname,
        p.ClientType AS client_type,
        p.BranchCode AS branch_code
    FROM @PageRows p
    INNER JOIN ai.ClientRef r ON r.UniqueNumber = p.UniqueNumber
    ORDER BY p.Fullname, p.UniqueNumber;
END
GO

CREATE OR ALTER PROCEDURE ai.GetClient
    @Branches ai.BranchList READONLY,
    @ClientRef UNIQUEIDENTIFIER
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;
    SELECT
        r.ClientRef AS client_ref,
        c.Fullname AS fullname,
        c.ClientType AS client_type,
        c.InvestmentStrategy AS investment_strategy,
        c.MandateType AS mandate_type,
        c.BranchCode AS branch_code,
        c.Status AS status
    FROM ai.ClientRef r
    INNER JOIN ai.vw_Client c ON c.UniqueNumber = r.UniqueNumber AND c.IsCurrent = 1
    INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
    WHERE r.ClientRef = @ClientRef;
END
GO

CREATE OR ALTER PROCEDURE ai.CountClients
    @Branches ai.BranchList READONLY
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    IF NOT EXISTS (SELECT 1 FROM @Branches)
    BEGIN SELECT CAST(0 AS INT) AS active_count; RETURN; END

    DECLARE @cnt INT =
    (
        SELECT COUNT(DISTINCT c.UniqueNumber)
        FROM ai.vw_Client c
        INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
        WHERE c.IsCurrent = 1
          AND EXISTS (SELECT 1 FROM ai.LatestValuation lv WHERE lv.UniqueNumber = c.UniqueNumber)
    );
    SELECT @cnt AS active_count;
END
GO

CREATE OR ALTER PROCEDURE ai.GetPortfolioSummary
    @Branches ai.BranchList READONLY,
    @ClientRef UNIQUEIDENTIFIER
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;

    DECLARE @UniqueNumber VARCHAR(50);
    SELECT @UniqueNumber = UniqueNumber FROM ai.ClientRef WHERE ClientRef = @ClientRef;
    IF @UniqueNumber IS NULL RETURN;

    IF NOT EXISTS (
        SELECT 1 FROM ai.vw_Client c
        INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
        WHERE c.UniqueNumber = @UniqueNumber AND c.IsCurrent = 1
    ) RETURN;

    DECLARE @AsOf DATE =
    (
        SELECT MAX(AsOfDate) FROM ai.LatestValuation WHERE UniqueNumber = @UniqueNumber
    );

    ;WITH latest AS (
        SELECT h.*
        FROM ai.vw_Holding h
        INNER JOIN ai.LatestValuation lv
            ON lv.UniqueNumber = h.UniqueNumber
           AND lv.DateKey = h.DateKey
           AND lv.SourceKey = h.SourceKey
        WHERE h.UniqueNumber = @UniqueNumber
    )
    SELECT
        @ClientRef AS client_ref,
        CONVERT(VARCHAR(40), SUM(ISNULL(MarketValueZAR, MarketValue))) AS total_zar,
        CONVERT(VARCHAR(40), SUM(ISNULL(MarketValueZAR, MarketValue) - ISNULL(BookCost, 0))) AS unrealised_gain,
        @AsOf AS data_as_of
    FROM latest;

    SELECT
        ISNULL(SecurityTypeGroup, N'Unknown') AS security_type_group,
        CONVERT(VARCHAR(40), SUM(ISNULL(MarketValueZAR, MarketValue))) AS value_zar
    FROM (
        SELECT h.SecurityTypeGroup, h.MarketValueZAR, h.MarketValue
        FROM ai.vw_Holding h
        INNER JOIN ai.LatestValuation lv
            ON lv.UniqueNumber = h.UniqueNumber
           AND lv.DateKey = h.DateKey
           AND lv.SourceKey = h.SourceKey
        WHERE h.UniqueNumber = @UniqueNumber
    ) x
    GROUP BY SecurityTypeGroup
    ORDER BY SUM(ISNULL(MarketValueZAR, MarketValue)) DESC;
END
GO

CREATE OR ALTER PROCEDURE ai.GetClientHoldings
    @Branches ai.BranchList READONLY,
    @ClientRef UNIQUEIDENTIFIER,
    @SecurityFilter NVARCHAR(100) = NULL,
    @ShareType NVARCHAR(50) = NULL,
    @Page INT = 1,
    @PageSize INT = 250
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SET @Page = CASE WHEN @Page < 1 THEN 1 ELSE @Page END;
    SET @PageSize = CASE WHEN @PageSize < 1 THEN 250 WHEN @PageSize > 250 THEN 250 ELSE @PageSize END;
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;

    DECLARE @UniqueNumber VARCHAR(50);
    SELECT @UniqueNumber = UniqueNumber FROM ai.ClientRef WHERE ClientRef = @ClientRef;
    IF @UniqueNumber IS NULL RETURN;
    IF NOT EXISTS (
        SELECT 1 FROM ai.vw_Client c
        INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
        WHERE c.UniqueNumber = @UniqueNumber AND c.IsCurrent = 1
    ) RETURN;

    SELECT
        h.Ticker AS ticker,
        h.ISIN AS isin,
        h.SecurityName AS security_name,
        h.SecurityTypeGroup AS security_type_group,
        h.ShareType AS share_type,
        CONVERT(VARCHAR(40), h.Quantity) AS quantity,
        CONVERT(VARCHAR(40), h.Price) AS price,
        CONVERT(VARCHAR(40), h.MarketValue) AS market_value,
        h.CurrencyCode AS currency,
        CONVERT(VARCHAR(40), h.FxRate) AS fx_rate,
        CONVERT(VARCHAR(40), h.MarketValueZAR) AS market_value_zar,
        lv.AsOfDate AS data_as_of
    FROM ai.vw_Holding h
    INNER JOIN ai.LatestValuation lv
        ON lv.UniqueNumber = h.UniqueNumber
       AND lv.DateKey = h.DateKey
       AND lv.SourceKey = h.SourceKey
    WHERE h.UniqueNumber = @UniqueNumber
      AND (
            @SecurityFilter IS NULL
            OR h.Ticker LIKE N'%' + REPLACE(REPLACE(@SecurityFilter, N'%', N'[%]'), N'_', N'[_]') + N'%'
            OR h.ISIN LIKE N'%' + REPLACE(REPLACE(@SecurityFilter, N'%', N'[%]'), N'_', N'[_]') + N'%'
            OR h.SecurityName LIKE N'%' + REPLACE(REPLACE(@SecurityFilter, N'%', N'[%]'), N'_', N'[_]') + N'%'
          )
      AND (@ShareType IS NULL OR h.ShareType = @ShareType)
    ORDER BY h.MarketValueZAR DESC
    OFFSET (@Page - 1) * @PageSize ROWS FETCH NEXT @PageSize ROWS ONLY;
END
GO

CREATE OR ALTER PROCEDURE ai.SearchSecurities
    @Query NVARCHAR(200),
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SET @Page = CASE WHEN @Page < 1 THEN 1 ELSE @Page END;
    SET @PageSize = CASE WHEN @PageSize < 1 THEN 50 WHEN @PageSize > 50 THEN 50 ELSE @PageSize END;
    DECLARE @Q NVARCHAR(200) = LTRIM(RTRIM(ISNULL(@Query, N'')));
    IF LEN(@Q) < 2 BEGIN RAISERROR(N'Search query minimum length is 2', 16, 1); RETURN; END
    SET @Q = REPLACE(REPLACE(@Q, N'%', N'[%]'), N'_', N'[_]');

    SELECT
        SecurityKey AS security_key,
        ISIN AS isin,
        Ticker AS ticker,
        SecurityName AS security_name,
        SecurityTypeGroup AS security_type_group,
        ShareType AS share_type,
        CurrencyCode AS currency
    FROM ai.vw_Security
    WHERE Ticker LIKE N'%' + @Q + N'%'
       OR ISIN LIKE N'%' + @Q + N'%'
       OR SecurityName LIKE N'%' + @Q + N'%'
    ORDER BY Ticker
    OFFSET (@Page - 1) * @PageSize ROWS FETCH NEXT @PageSize ROWS ONLY;
END
GO

CREATE OR ALTER PROCEDURE ai.GetSecurity
    @SecurityKey INT
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SELECT
        SecurityKey AS security_key,
        ISIN AS isin,
        Ticker AS ticker,
        SecurityName AS security_name,
        SecurityTypeGroup AS security_type_group,
        ShareType AS share_type,
        CurrencyCode AS currency
    FROM ai.vw_Security
    WHERE SecurityKey = @SecurityKey;
END
GO

CREATE OR ALTER PROCEDURE ai.FindClientsBySecurity
    @Branches ai.BranchList READONLY,
    @Ticker NVARCHAR(50) = NULL,
    @ISIN NVARCHAR(20) = NULL,
    @ShareType NVARCHAR(50) = NULL,
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SET @Page = CASE WHEN @Page < 1 THEN 1 ELSE @Page END;
    SET @PageSize = CASE WHEN @PageSize < 1 THEN 50 WHEN @PageSize > 50 THEN 50 ELSE @PageSize END;
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;
    IF @Ticker IS NULL AND @ISIN IS NULL BEGIN RAISERROR(N'ticker or isin required', 16, 1); RETURN; END

    INSERT INTO ai.ClientRef (UniqueNumber)
    SELECT DISTINCT h.UniqueNumber
    FROM ai.vw_Holding h
    INNER JOIN @Branches b ON b.BranchCode = h.BranchCode
    INNER JOIN ai.LatestValuation lv
        ON lv.UniqueNumber = h.UniqueNumber AND lv.DateKey = h.DateKey AND lv.SourceKey = h.SourceKey
    WHERE (@Ticker IS NULL OR h.Ticker = @Ticker)
      AND (@ISIN IS NULL OR h.ISIN = @ISIN)
      AND (@ShareType IS NULL OR h.ShareType = @ShareType)
      AND NOT EXISTS (SELECT 1 FROM ai.ClientRef r WHERE r.UniqueNumber = h.UniqueNumber);

    SELECT DISTINCT
        r.ClientRef AS client_ref,
        h.ClientFullname AS fullname,
        h.ClientType AS client_type,
        h.BranchCode AS branch_code,
        h.Ticker AS ticker,
        h.ShareType AS share_type
    FROM ai.vw_Holding h
    INNER JOIN @Branches b ON b.BranchCode = h.BranchCode
    INNER JOIN ai.LatestValuation lv
        ON lv.UniqueNumber = h.UniqueNumber AND lv.DateKey = h.DateKey AND lv.SourceKey = h.SourceKey
    INNER JOIN ai.ClientRef r ON r.UniqueNumber = h.UniqueNumber
    WHERE (@Ticker IS NULL OR h.Ticker = @Ticker)
      AND (@ISIN IS NULL OR h.ISIN = @ISIN)
      AND (@ShareType IS NULL OR h.ShareType = @ShareType)
    ORDER BY h.ClientFullname
    OFFSET (@Page - 1) * @PageSize ROWS FETCH NEXT @PageSize ROWS ONLY;
END
GO

CREATE OR ALTER PROCEDURE ai.ListStaleValuations
    @Branches ai.BranchList READONLY,
    @MaxAgeBusinessDays INT = 2,
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    SET @Page = CASE WHEN @Page < 1 THEN 1 ELSE @Page END;
    SET @PageSize = CASE WHEN @PageSize < 1 THEN 50 WHEN @PageSize > 50 THEN 50 ELSE @PageSize END;
    IF NOT EXISTS (SELECT 1 FROM @Branches) RETURN;

    DECLARE @Cutoff DATE = DATEADD(DAY, -(@MaxAgeBusinessDays + 4), CAST(SYSUTCDATETIME() AS DATE));

    INSERT INTO ai.ClientRef (UniqueNumber)
    SELECT DISTINCT lv.UniqueNumber
    FROM ai.LatestValuation lv
    INNER JOIN ai.vw_Client c ON c.UniqueNumber = lv.UniqueNumber AND c.IsCurrent = 1
    INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
    WHERE lv.AsOfDate < @Cutoff
      AND NOT EXISTS (SELECT 1 FROM ai.ClientRef r WHERE r.UniqueNumber = lv.UniqueNumber);

    SELECT
        r.ClientRef AS client_ref,
        c.Fullname AS fullname,
        c.BranchCode AS branch_code,
        lv.AsOfDate AS data_as_of,
        lv.SourceKey AS source_key
    FROM ai.LatestValuation lv
    INNER JOIN ai.vw_Client c ON c.UniqueNumber = lv.UniqueNumber AND c.IsCurrent = 1
    INNER JOIN @Branches b ON b.BranchCode = c.BranchCode
    INNER JOIN ai.ClientRef r ON r.UniqueNumber = lv.UniqueNumber
    WHERE lv.AsOfDate < @Cutoff
    ORDER BY lv.AsOfDate ASC
    OFFSET (@Page - 1) * @PageSize ROWS FETCH NEXT @PageSize ROWS ONLY;
END
GO

CREATE OR ALTER PROCEDURE ai.WriteAudit
    @RequestId VARCHAR(64),
    @PrincipalId NVARCHAR(256),
    @ToolName VARCHAR(128),
    @Permission VARCHAR(64) = NULL,
    @ArgsHash CHAR(64) = NULL,
    @Outcome VARCHAR(32),
    @RowCount INT = NULL,
    @DurationMs INT = NULL,
    @ErrorCode VARCHAR(64) = NULL
WITH EXECUTE AS OWNER
AS
BEGIN
    SET NOCOUNT ON;
    INSERT INTO ai.AuditLog (RequestId, PrincipalId, ToolName, Permission, ArgsHash, Outcome, [RowCount], DurationMs, ErrorCode)
    VALUES (@RequestId, @PrincipalId, @ToolName, @Permission, @ArgsHash, @Outcome, @RowCount, @DurationMs, @ErrorCode);
END
GO
