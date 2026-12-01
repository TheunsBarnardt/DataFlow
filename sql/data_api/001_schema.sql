-- Otto1890 Data Api — 001 schema (Otto1890_DataApi only)
-- Cross-db: DM_Wealth.EmployeeLookup for branch ACL. No objects created on DM_Wealth / DataMart.
USE [Otto1890_DataApi];
GO

IF NOT EXISTS (SELECT 1 FROM sys.schemas WHERE name = N'ai')
    EXEC(N'CREATE SCHEMA ai');
GO
IF NOT EXISTS (SELECT 1 FROM sys.schemas WHERE name = N'security')
    EXEC(N'CREATE SCHEMA security');
GO

IF OBJECT_ID(N'ai.ClientRef', N'U') IS NULL
BEGIN
    CREATE TABLE ai.ClientRef (
        ClientRef       UNIQUEIDENTIFIER NOT NULL CONSTRAINT DF_ai_ClientRef DEFAULT NEWSEQUENTIALID(),
        UniqueNumber    VARCHAR(50)      NOT NULL,
        CreatedAt       DATETIME2(0)     NOT NULL CONSTRAINT DF_ai_ClientRef_CreatedAt DEFAULT SYSUTCDATETIME(),
        CONSTRAINT PK_ai_ClientRef PRIMARY KEY (ClientRef),
        CONSTRAINT UQ_ai_ClientRef_UniqueNumber UNIQUE (UniqueNumber)
    );
END
GO

IF OBJECT_ID(N'ai.LatestValuation', N'U') IS NULL
BEGIN
    CREATE TABLE ai.LatestValuation (
        UniqueNumber    VARCHAR(50)  NOT NULL,
        SourceKey       INT          NOT NULL,
        DateKey         INT          NOT NULL,
        AsOfDate        DATE         NOT NULL,
        RefreshedAt     DATETIME2(0) NOT NULL CONSTRAINT DF_ai_LatestValuation_RefreshedAt DEFAULT SYSUTCDATETIME(),
        CONSTRAINT PK_ai_LatestValuation PRIMARY KEY (UniqueNumber, SourceKey)
    );
END
GO

IF OBJECT_ID(N'ai.AuditLog', N'U') IS NULL
BEGIN
    CREATE TABLE ai.AuditLog (
        AuditId         BIGINT IDENTITY(1,1) NOT NULL,
        RequestId       VARCHAR(64)   NOT NULL,
        PrincipalId     NVARCHAR(256) NOT NULL,
        ToolName        VARCHAR(128)  NOT NULL,
        Permission      VARCHAR(64)   NULL,
        ArgsHash        CHAR(64)      NULL,
        Outcome         VARCHAR(32)   NOT NULL,
        [RowCount]      INT           NULL,
        DurationMs      INT           NULL,
        ErrorCode       VARCHAR(64)   NULL,
        CreatedAt       DATETIME2(3)  NOT NULL CONSTRAINT DF_ai_AuditLog_CreatedAt DEFAULT SYSUTCDATETIME(),
        CONSTRAINT PK_ai_AuditLog PRIMARY KEY (AuditId)
    );
    CREATE INDEX IX_ai_AuditLog_Principal_Created ON ai.AuditLog (PrincipalId, CreatedAt DESC);
    CREATE INDEX IX_ai_AuditLog_RequestId ON ai.AuditLog (RequestId);
END
GO

-- Live branches from DM_Wealth.EmployeeLookup (read-only reference; no objects on DM_Wealth)
IF OBJECT_ID(N'security.vw_PrincipalBranches', N'V') IS NOT NULL
    DROP VIEW security.vw_PrincipalBranches;
GO
CREATE VIEW security.vw_PrincipalBranches
AS
SELECT DISTINCT
    LTRIM(RTRIM(e.[E-mail address for e-mailer])) AS Email,
    LTRIM(RTRIM(e.[Partner])) AS Partner,
    LTRIM(RTRIM(e.[BR])) AS BranchCode,
    LTRIM(RTRIM(e.[Clean Name])) AS CleanName
FROM [DM_Wealth].dbo.EmployeeLookup AS e WITH (NOLOCK)
WHERE e.[BR] IS NOT NULL AND LTRIM(RTRIM(e.[BR])) <> N'';
GO

-- Optional ACL table (prefer live branch injection)
IF OBJECT_ID(N'security.UserClientAccess', N'U') IS NULL
BEGIN
    CREATE TABLE security.UserClientAccess (
        UserId       UNIQUEIDENTIFIER NOT NULL,
        UniqueNumber VARCHAR(50)      NOT NULL,
        ValidFrom    DATE             NOT NULL,
        ValidTo      DATE             NULL,
        CONSTRAINT PK_UserClientAccess PRIMARY KEY (UserId, UniqueNumber)
    );
END
GO
